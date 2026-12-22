import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import '../../widgets/channel_symbol.dart';
import '../../widgets/inline_feedback.dart';
import '../../state/app_store.dart' show StripParts;
import '../controller.dart';
import '../mixer_layers.dart';
import '../strip_layout.dart';
import '../surface_layout.dart';
import 'arrange_musician.dart';
import 'layout_gestures.dart';
import 'layout_pictures.dart';
import 'nameplate.dart';

part 'layout_panel_strips.dart';
part 'layout_panel_pages.dart';

/// Leaves the edit without saving, and asks first if that loses something.
Future<void> cancelLayoutEdit(
  BuildContext context,
  MixerController controller,
) async {
  final edit = controller.edit;
  if (edit.changed) {
    final discard = await showConsoleChoice<bool>(
      context,
      title: 'Discard changes?',
      message: 'The layout goes back to how it was before this edit.',
      cancelLabel: 'Keep editing',
      actions: const [
        ConsoleDialogAction(
          label: 'Discard',
          value: true,
          variant: ConsoleButtonVariant.danger,
        ),
      ],
    );
    if (discard != true) return;
  }
  edit.cancel();
}

abstract final class LayoutPanelMetrics {
  static const tabsHeight = AppDesign.controlHeight + 2 * AppDesign.spaceXs;
  static const width = AppDesign.touchTarget * 7;

  /// Share of a narrow window the open panel covers.
  static const coverage = .48;
}

/// Takes the place of the mixer toolbar during an edit, at the same height.
class LayoutEditBar extends StatefulWidget {
  final MixerController controller;
  final bool compact;
  const LayoutEditBar({
    super.key,
    required this.controller,
    required this.compact,
  });

  @override
  State<LayoutEditBar> createState() => _LayoutEditBarState();
}

class _LayoutEditBarState extends State<LayoutEditBar> {
  bool _saving = false;
  bool _failed = false;

  Future<void> _done() async {
    setState(() => _saving = true);
    var failed = false;
    try {
      await widget.controller.edit.done();
    } catch (_) {
      failed = true;
    }
    if (!mounted) return;
    setState(() {
      _saving = false;
      _failed = failed;
    });
  }

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final edit = widget.controller.edit;
    final name = widget.controller.activeLayer.name;
    return ConsoleNoticeSlot(
      child: ConsoleControlBar(
        verticalPadding: AppDesign.toolbarVerticalPadding,
        minHeight: widget.compact
            ? AppDesign.toolbarCompactHeight
            : AppDesign.toolbarHeight,
        horizontalPadding: AppDesign.spaceSm,
        decoration: BoxDecoration(
          color: palette.panel,
          border: Border(bottom: BorderSide(color: palette.accent)),
        ),
        child: Row(
          children: [
            ConsoleIconButton(
              label: 'Cancel',
              onPressed: _saving
                  ? null
                  : () => cancelLayoutEdit(context, widget.controller),
              child: const Icon(Icons.close),
            ),
            const SizedBox(width: AppDesign.spaceXs),
            Semantics(
              label: 'Controls locked',
              child: Icon(
                Icons.lock_outline,
                size: AppDesign.iconSize,
                color: palette.amber,
              ),
            ),
            const SizedBox(width: AppDesign.spaceSm),
            Expanded(
              child: Semantics(
                liveRegion: true,
                child: ConsoleText(
                  _failed ? 'Could not save' : name,
                  role: ConsoleTextRole.controlLabel,
                  tone: _failed
                      ? ConsoleTextTone.danger
                      : ConsoleTextTone.normal,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ),
            ConsoleIconButton(
              label: 'Undo',
              onPressed: edit.canUndo && !_saving ? edit.undo : null,
              child: Icon(
                Icons.undo,
                color: edit.canUndo
                    ? null
                    : palette.mutedText.withValues(alpha: .4),
              ),
            ),
            ConsoleIconButton(
              label: 'Redo',
              onPressed: edit.canRedo && !_saving ? edit.redo : null,
              child: Icon(
                Icons.redo,
                color: edit.canRedo
                    ? null
                    : palette.mutedText.withValues(alpha: .4),
              ),
            ),
            const SizedBox(width: AppDesign.spaceSm),
            ConsoleButton(
              label: 'Done',
              variant: ConsoleButtonVariant.primary,
              size: ConsoleButtonSize.regular,
              onPressed: _saving ? null : _done,
            ),
          ],
        ),
      ),
    );
  }
}

/// Tools for the edit. Beside the strips it is always open; [overlay] is the
/// form for a narrow window, where a tab opens and closes it.
class LayoutPanel extends StatelessWidget {
  final MixerController controller;
  final LayoutGestures gestures;

  /// Begins to carry a channel from the panel to the strips.
  final LayoutDrag? Function(MixerChannel channel, Offset at) onCarry;
  final bool overlay;
  final double? height;

  /// The edit bar, where the panel holds it.
  final Widget? toolbar;
  const LayoutPanel({
    super.key,
    required this.controller,
    required this.gestures,
    required this.onCarry,
    this.overlay = false,
    this.height,
    this.toolbar,
  });

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final edit = controller.edit;
    final tab = overlay ? edit.tab : edit.tab ?? EditTab.strips;
    final tabs = Container(
      height: LayoutPanelMetrics.tabsHeight,
      padding: const EdgeInsets.all(AppDesign.spaceXs),
      child: Row(
        spacing: AppDesign.spaceXs,
        children: [
          for (final option in EditTab.values)
            Expanded(
              child: _Tile(
                label: option.label,
                height: AppDesign.controlHeight,
                caption: option.label,
                selected: option == tab,
                onTap: () =>
                    edit.open(overlay && option == tab ? null : option),
                child: Icon(switch (option) {
                  EditTab.strips => Icons.tune,
                  EditTab.channels => Icons.apps,
                  EditTab.pages => Icons.layers_outlined,
                  EditTab.sidebar => Icons.view_sidebar_outlined,
                }, size: AppDesign.iconSize),
              ),
            ),
        ],
      ),
    );
    final body = tab == null
        ? null
        : InlineFeedbackScope(
            expand: true,
            builder: (context) => SingleChildScrollView(
              key: PageStorageKey(('layout-panel', tab)),
              primary: false,
              padding: const EdgeInsets.fromLTRB(
                AppDesign.spaceMd,
                AppDesign.spaceXs,
                AppDesign.spaceMd,
                AppDesign.spaceLg,
              ),
              child: switch (tab) {
                EditTab.strips => _StripsTab(controller),
                EditTab.channels => _ChannelsTab(controller, gestures, onCarry),
                EditTab.pages => _PagesTab(controller, gestures),
                EditTab.sidebar => _SidebarTab(controller, gestures),
              },
            ),
          );
    return Material(
      color: palette.processingPanel,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          ?toolbar,
          if (!overlay) tabs,
          if (body != null)
            overlay
                ? SizedBox(height: height, child: body)
                : Expanded(child: body),
          if (overlay) tabs,
        ],
      ),
    );
  }
}

/// A picture to tap. The accent marks the one choice of a group that is
/// [selected]. A part that can be [on] or off is plain while on; off, it is
/// dimmed and struck through. [label] is spoken, and shown on hold.
class _Tile extends StatelessWidget {
  final String label;
  final Widget child;
  final bool selected;
  final bool? on;
  final String? caption;
  final String? reason;

  /// Something to know about a part that is on, in place of its picture.
  final String? note;
  final double height;
  final Color? foot;
  final EdgeInsets padding;
  final VoidCallback? onTap;
  const _Tile({
    required this.label,
    required this.child,
    required this.onTap,
    this.selected = false,
    this.on,
    this.caption,
    this.reason,
    this.note,
    this.height = AppDesign.controlHeight,
    this.foot,
    this.padding = const EdgeInsets.all(AppDesign.spaceXs),
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final enabled = onTap != null && reason == null;
    final name = [label, ?note, ?reason].join('. ');
    final off = on == false;
    final color = selected ? p.accent : p.text;
    return Semantics(
      button: true,
      excludeSemantics: true,
      enabled: enabled,
      selected: selected,
      toggled: on,
      label: name,
      onTap: enabled ? onTap : null,
      child: Tooltip(
        message: name,
        child: Material(
          color: selected
              ? p.processingSelected
              : off || !enabled
              ? Colors.transparent
              : p.keyFill,
          clipBehavior: Clip.antiAlias,
          shape: RoundedRectangleBorder(
            borderRadius: AppDesign.actionCorners,
            side: BorderSide(
              color: selected ? p.accent : p.keyBorder,
              width: selected ? 1.5 : 1,
            ),
          ),
          child: InkWell(
            onTap: enabled ? onTap : null,
            child: SizedBox(
              height: height,
              child: Stack(
                children: [
                  Positioned.fill(
                    child: Opacity(
                      opacity: !enabled || off ? .4 : 1,
                      child: _face(p, color),
                    ),
                  ),
                  if (off && enabled)
                    Positioned(
                      top: AppDesign.spaceXs / 2,
                      right: AppDesign.spaceXs / 2,
                      child: Icon(
                        Icons.visibility_off,
                        size: AppDesign.caption,
                        color: p.mutedText,
                      ),
                    ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _face(ConsolePalette p, Color color) => Column(
    children: [
      Expanded(
        child: Padding(
          padding: padding,
          child: IconTheme.merge(
            data: IconThemeData(color: color),
            child: Center(
              child: note == null
                  ? child
                  : Text(
                      note!,
                      maxLines: 2,
                      textAlign: TextAlign.center,
                      style: AppDesign.type(
                        AppDesign.caption,
                        color: p.amber,
                        weight: FontWeight.w700,
                      ),
                    ),
            ),
          ),
        ),
      ),
      if (caption case final caption?)
        Container(
          width: double.infinity,
          color: foot,
          padding: const EdgeInsets.fromLTRB(
            AppDesign.spaceXs,
            1,
            AppDesign.spaceXs,
            AppDesign.spaceXs,
          ),
          child: Text(
            caption,
            maxLines: 1,
            textAlign: TextAlign.center,
            overflow: TextOverflow.ellipsis,
            style: AppDesign.type(
              AppDesign.caption,
              weight: FontWeight.w600,
              color: foot == null ? color : p.inkOn(foot!),
            ),
          ),
        ),
    ],
  );
}

const _tileGap = AppDesign.spaceSm;

/// How many tiles of at least [least] points fit in a row, and their width.
(int, double) _columns(double width, double least) {
  final columns = ((width + _tileGap) / (least + _tileGap)).floor().clamp(
    1,
    99,
  );
  return (
    columns,
    ((width - _tileGap * (columns - 1)) / columns).floorToDouble(),
  );
}

/// Equal tiles, as many in a row as fit at [least] points each.
class _Tiles extends StatelessWidget {
  final double least;
  final List<Widget> children;
  const _Tiles({required this.least, required this.children});

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final (_, width) = _columns(box.maxWidth, least);
      return Wrap(
        spacing: _tileGap,
        runSpacing: _tileGap,
        children: [
          for (final child in children) SizedBox(width: width, child: child),
        ],
      );
    },
  );
}

/// Equal tiles to drag into another order. The others make room at once.
class _SortTiles extends StatefulWidget {
  final LayoutGestures gestures;
  final double least, height;
  final List<String> keys;
  final Widget Function(String key) tile;

  /// Puts a tile at a place in the order from before the drag.
  final void Function(String key, int to) place;

  /// Stays behind the others.
  final Widget? last;
  const _SortTiles({
    required this.gestures,
    required this.least,
    required this.height,
    required this.keys,
    required this.tile,
    required this.place,
    this.last,
  });

  @override
  State<_SortTiles> createState() => _SortTilesState();
}

class _SortTilesState extends State<_SortTiles> {
  String? _held;
  Offset _at = Offset.zero;
  int _across = 1;
  double _width = 0;

  Offset _place(int index) => Offset(
    index % _across * (_width + _tileGap),
    index ~/ _across * (widget.height + _tileGap),
  );

  LayoutDrag? _lift(String key, Offset at) {
    final box = context.findRenderObject() as RenderBox;
    final from = widget.keys.indexOf(key);
    final last = widget.keys.length - 1;
    final grab = box.globalToLocal(at) - _place(from);
    final edit = widget.gestures.controller.edit;
    var to = from;
    late final EdgeDraggingAutoScroller scroll;
    var pointer = at;
    void move(Offset now) {
      if (!mounted) return;
      pointer = now;
      setState(() => _at = box.globalToLocal(now) - grab);
      final column = ((_at.dx + _width / 2) / (_width + _tileGap)).floor();
      final row = ((_at.dy + widget.height / 2) / (widget.height + _tileGap))
          .floor()
          .clamp(0, last ~/ _across);
      final next = (row * _across + column.clamp(0, _across - 1)).clamp(
        0,
        last,
      );
      if (next != to) {
        to = next;
        edit.attempt(next == from ? null : () => widget.place(key, next));
      }
      scroll.startAutoScrollIfNecessary(
        box.localToGlobal(_at) & Size(_width, widget.height),
      );
    }

    scroll = EdgeDraggingAutoScroller(
      Scrollable.of(context),
      velocityScalar: 20,
      onScrollViewScrolled: () {
        if (_held != null) move(pointer);
      },
    );
    _held = key;
    return LayoutDrag(
      move: move,
      end: () {
        scroll.stopAutoScroll();
        if (mounted) setState(() => _held = null);
      },
    );
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final (across, width) = _columns(box.maxWidth, widget.least);
      _across = across;
      _width = width;
      final count = widget.keys.length + (widget.last == null ? 0 : 1);
      final rows = (count / _across).ceil();
      final still = MediaQuery.disableAnimationsOf(context);
      Widget slot(int index, String key) {
        final held = key == _held;
        final at = held ? _at : _place(index);
        return AnimatedPositioned(
          key: ValueKey(key),
          duration: held || still ? Duration.zero : ConsoleMotion.page,
          curve: Curves.easeOutCubic,
          left: at.dx,
          top: at.dy,
          width: _width,
          height: widget.height,
          child: Listener(
            onPointerDown: (event) => widget.gestures.press(
              context,
              event,
              (at) => _lift(key, at),
              // One column sorts up and down, which is also how it scrolls.
              axis: event.kind == PointerDeviceKind.mouse || _across == 1
                  ? null
                  : Axis.horizontal,
              patient: true,
            ),
            child: held
                ? LiftedCard(child: widget.tile(key))
                : widget.tile(key),
          ),
        );
      }

      return SizedBox(
        height: math.max(0, rows * (widget.height + _tileGap) - _tileGap),
        child: Stack(
          clipBehavior: Clip.none,
          children: [
            for (final (index, key) in widget.keys.indexed)
              if (key != _held) slot(index, key),
            if (widget.last case final last?)
              Positioned(
                left: _place(count - 1).dx,
                top: _place(count - 1).dy,
                width: _width,
                height: widget.height,
                child: last,
              ),
            if (widget.keys.indexOf(_held ?? '') case final index
                when index >= 0)
              slot(index, _held!),
          ],
        ),
      );
    },
  );
}

/// A channel under the pointer while it is over the panel.
class CarriedTile extends StatelessWidget {
  final MixerChannel channel;
  final bool removes;
  const CarriedTile(this.channel, {super.key, this.removes = false});

  @override
  Widget build(BuildContext context) => _ChannelTile(
    channel,
    icon: removes ? Icons.visibility_off_outlined : null,
    onTap: () {},
  );
}

class _ChannelTile extends StatelessWidget {
  final MixerChannel channel;
  final bool? on;
  final IconData? icon;
  final String? label;
  final VoidCallback onTap;
  const _ChannelTile(
    this.channel, {
    required this.onTap,
    this.on,
    this.icon,
    this.label,
  });

  @override
  Widget build(BuildContext context) => _Tile(
    label: label ?? channel.name,
    height: AppDesign.controlHeight + AppDesign.spaceLg,
    on: on,
    caption: channel.name,
    foot: mixerTapeColor(ConsolePalette.of(context), channel),
    onTap: onTap,
    child: icon != null
        ? Icon(icon, size: AppDesign.iconSize)
        : channel.showsArtwork
        ? SizedBox.square(
            dimension: AppDesign.space2xl,
            child: ChannelIconArtwork(channel.icon),
          )
        : Text(
            channel.number,
            style: AppDesign.type(
              AppDesign.controlLabel,
              weight: FontWeight.w600,
            ),
          ),
  );
}

/// A name for what follows, with actions on it at the end.
class _Heading extends StatelessWidget {
  final String label;
  final List<Widget> actions;
  const _Heading(this.label, {this.actions = const []});

  @override
  Widget build(BuildContext context) => SizedBox(
    height: actions.isEmpty ? AppDesign.space2xl : AppDesign.touchTarget,
    child: Row(
      children: [
        Expanded(
          child: ConsoleText(
            label,
            tone: ConsoleTextTone.muted,
            weight: FontWeight.w600,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
        ...actions,
      ],
    ),
  );
}

/// Buttons that belong together, joined in one frame.
class _Bar extends StatelessWidget {
  final List<Widget> children;
  const _Bar({required this.children});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return DecoratedBox(
      decoration: BoxDecoration(
        color: p.keyFill,
        borderRadius: AppDesign.actionCorners,
        border: Border.all(color: p.keyBorder),
      ),
      child: Row(children: children),
    );
  }
}

Widget _action(String label, IconData icon, VoidCallback? onTap) =>
    ConsoleIconButton(
      label: label,
      onPressed: onTap,
      child: Opacity(
        opacity: onTap == null ? .3 : 1,
        child: Icon(icon, size: AppDesign.iconSize),
      ),
    );

const _gap = SizedBox(height: AppDesign.spaceMd);
