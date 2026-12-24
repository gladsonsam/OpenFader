import 'dart:async';
import 'dart:convert' show jsonDecode;
import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/plain_key.dart';
import '../../ui/console.dart';
import '../../widgets/channel_symbol.dart';
import '../../widgets/inline_feedback.dart';
import '../../state/app_store.dart' show StripParts;
import '../controller.dart';
import '../custom_buttons.dart';
import '../layout_match.dart' show LayoutPlace;
import '../mixer_layers.dart';
import '../page_fit.dart';
import '../page_layout.dart';
import '../strip_layout.dart';
import '../surface_layout.dart';
import 'banks.dart' show showMixerGroupMembership, showMixerMuteGroups;
import 'bar_keys.dart';
import 'custom_button.dart';
import 'hold_to_edit.dart';
import 'layout_gestures.dart';
import 'layout_pictures.dart';
import 'nameplate.dart';
import 'own_page.dart' show channelPieces;
import 'piece_button.dart';

part 'layout_panel_strips.dart';
part 'layout_panel_bars.dart';
part 'layout_panel_buttons.dart';
part 'layout_panel_channels.dart';
part 'layout_panel_monitor.dart';
part 'layout_panel_pages.dart';
part 'layout_panel_pieces.dart';
part 'layout_panel_sizes.dart';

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

/// On a page built from pieces this adds them.
String _tabLabel(EditTab tab, MixerController controller) =>
    tab == EditTab.channels && controller.pageLayout != null
    ? 'Add'
    : tab.label;

IconData _tabIcon(EditTab tab, MixerController controller) => switch (tab) {
  EditTab.channels when controller.pageLayout != null => Icons.add_box_outlined,
  EditTab.strips => Icons.tune,
  EditTab.channels => Icons.apps,
  EditTab.pages => Icons.layers_outlined,
  EditTab.bars => Icons.view_sidebar_outlined,
  EditTab.buttons => Icons.crop_16_9,
};

/// What an edit is mostly about. The others are in the menu behind the last.
const _mainTabs = [EditTab.strips, EditTab.channels, EditTab.pages];

/// The open part that has no key of its own.
EditTab? _otherTab(LayoutEdit edit) =>
    _mainTabs.contains(edit.tab) ? null : edit.tab;

/// The other parts, and what is needed rarely.
void _showOthers(BuildContext anchor, MixerController controller) {
  final edit = controller.edit;
  unawaited(
    showConsoleMore(anchor, [
      for (final tab in EditTab.values)
        if (!_mainTabs.contains(tab))
          ConsoleMoreAction(
            _tabLabel(tab, controller),
            _tabIcon(tab, controller),
            on: tab == edit.tab,
            (_) => edit.open(tab == edit.tab ? null : tab),
          ),
      if (!edit.looking && edit.canRedo)
        ConsoleMoreAction('Redo', Icons.redo, (_) {
          if (edit.canRedo) edit.redo();
        }),
    ]),
  );
}

/// Takes the place of the mixer toolbar during an edit, at the same size.
class LayoutEditBar extends StatefulWidget {
  final MixerController controller;
  final bool compact;

  /// Stacked, in the sidebar of a phone on its side.
  final bool side;
  const LayoutEditBar({
    super.key,
    required this.controller,
    required this.compact,
    this.side = false,
  });

  @override
  State<LayoutEditBar> createState() => _LayoutEditBarState();
}

class _LayoutEditBarState extends State<LayoutEditBar> {
  bool _saving = false;

  Future<void> _done() async {
    setState(() => _saving = true);
    var failed = false;
    try {
      await widget.controller.edit.done();
    } catch (_) {
      failed = true;
    }
    if (!mounted) return;
    setState(() => _saving = false);
    if (failed) {
      showConsoleNotice(
        context,
        ConsoleNotice(
          'The layout could not be saved.',
          problem: true,
          action: 'Try again',
          onAction: () {
            if (mounted) unawaited(_done());
          },
        ),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final edit = widget.controller.edit;
    final cancel = ConsoleIconButton(
      label: 'Cancel',
      onPressed: _saving
          ? null
          : () => cancelLayoutEdit(context, widget.controller),
      child: const Icon(Icons.close),
    );
    Widget step(String label, IconData icon, bool can, VoidCallback action) =>
        ConsoleIconButton(
          label: label,
          onPressed: can && !_saving ? action : null,
          child: Icon(icon),
        );
    // A size that is only looked at has nothing to take back.
    final changes = !edit.looking;
    final undo = step('Undo', Icons.undo, changes && edit.canUndo, edit.undo);
    final done = ConsoleButton(
      label: 'Done',
      variant: ConsoleButtonVariant.primary,
      size: ConsoleButtonSize.regular,
      padding: ConsoleButtonPadding.tight,
      onPressed: _saving ? null : _done,
    );
    // The next taps say what a button does. Its keys stay in the bar, so what
    // was chosen can be seen, taken back and kept.
    final pointing = edit.pointing;
    final chosen = edit.pointed;
    final hint = ConsoleText(
      chosen.isNotEmpty
          ? chosen.map(buttonActionLabel).join(', ')
          : edit.pointsAtStrip
          ? 'Tap a strip'
          : 'Tap what it does',
      weight: FontWeight.w600,
      textAlign: widget.side ? TextAlign.center : null,
      maxLines: 2,
      overflow: TextOverflow.ellipsis,
    );
    final stop = ConsoleIconButton(
      label: 'Cancel the button',
      onPressed: edit.stopPointing,
      child: const Icon(Icons.close),
    );
    final undoPoint = step('Undo', Icons.undo, edit.canUndo, edit.undo);
    final list = Builder(
      builder: (anchor) => ConsoleIconButton(
        label: 'Choose from a list',
        onPressed: edit.pointsAtStrip
            ? null
            : () => showButtonActions(anchor, widget.controller),
        child: const Icon(Icons.format_list_bulleted),
      ),
    );
    final keep = ConsoleButton(
      label: 'OK',
      variant: ConsoleButtonVariant.primary,
      size: ConsoleButtonSize.regular,
      padding: ConsoleButtonPadding.tight,
      onPressed: chosen.isEmpty ? null : edit.endPointing,
    );
    if (widget.side) {
      Widget pair(Widget a, Widget b) => Row(
        mainAxisAlignment: MainAxisAlignment.spaceEvenly,
        children: [a, b],
      );
      return Container(
        color: palette.panel,
        padding: const EdgeInsets.all(AppDesign.spaceXs),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: AppDesign.spaceXs,
          children: pointing
              ? [
                  pair(stop, keep),
                  // As tall as the readout it lies over.
                  Expanded(
                    child: ConsoleNoticeSlot(
                      child: Column(
                        children: [
                          pair(undoPoint, list),
                          Expanded(child: Center(child: hint)),
                        ],
                      ),
                    ),
                  ),
                ]
              : [pair(cancel, undo), done],
        ),
      );
    }
    // A notice leaves Undo and Done free.
    Widget first(Widget key, List<Widget> rest) => Expanded(
      child: ConsoleNoticeSlot(
        corners: AppDesign.radius,
        child: Row(spacing: AppDesign.spaceXs, children: [key, ...rest]),
      ),
    );
    return ConsoleControlBar(
      verticalPadding: AppDesign.toolbarVerticalPadding,
      minHeight: widget.compact
          ? AppDesign.toolbarCompactHeight
          : AppDesign.toolbarHeight,
      startAir: AppDesign.keyAir,
      decoration: BoxDecoration(
        color: palette.panel,
        border: Border(bottom: BorderSide(color: palette.accent)),
      ),
      child: Row(
        spacing: AppDesign.spaceXs,
        children: pointing
            ? [
                first(stop, [Expanded(child: hint)]),
                undoPoint,
                list,
                keep,
              ]
            : [
                first(cancel, [
                  // Which page this changes. Its parts are at the lower edge.
                  if (widget.compact)
                    Expanded(
                      child: ConsoleText(
                        edit.page.name,
                        weight: FontWeight.w600,
                        textAlign: TextAlign.center,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    )
                  else ...[
                    for (final tab in _mainTabs)
                      Expanded(
                        child: _OpenKey(
                          label: _tabLabel(tab, widget.controller),
                          icon: _tabIcon(tab, widget.controller),
                          open: tab == edit.tab,
                          onPressed: () =>
                              edit.open(tab == edit.tab ? null : tab),
                        ),
                      ),
                    Expanded(child: _OthersKey(widget.controller)),
                  ],
                ]),
                if (widget.controller.pageLayout != null)
                  if (MediaQuery.sizeOf(context).width >=
                      AppDesign.settingsSidebarBreakpoint)
                    _SizeKeys(widget.controller)
                  else
                    Builder(
                      builder: (anchor) => _SizeKey(
                        size: edit.size,
                        label: 'Page sizes, ${edit.size.label}',
                        open: true,
                        onPressed: () =>
                            unawaited(_showSizes(anchor, widget.controller)),
                      ),
                    ),
                undo,
                done,
              ],
      ),
    );
  }
}

/// The parts of the edit in the sidebar of a phone on its side, under the keys
/// of the edit. A tap on the open one closes it.
class LayoutEditColumn extends StatelessWidget {
  final MixerController controller;
  final Widget toolbar;
  final double width;
  final bool left;
  const LayoutEditColumn({
    super.key,
    required this.controller,
    required this.toolbar,
    required this.width,
    required this.left,
  });

  @override
  Widget build(BuildContext context) {
    final edit = controller.edit;
    return Material(
      color: ConsolePalette.of(context).processingPanel,
      child: SizedBox(
        width: width,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            toolbar,
            Expanded(
              child: ConsoleNoticeSlot(
                child: SingleChildScrollView(
                  primary: false,
                  padding: const EdgeInsets.symmetric(
                    horizontal: AppDesign.spaceXs,
                  ),
                  child: Column(
                    spacing: AppDesign.spaceXs,
                    children: [
                      if (controller.pageLayout != null)
                        Builder(
                          builder: (anchor) => _OpenKey(
                            label: 'Size',
                            icon: _sizeIcon(edit.size),
                            open: false,
                            onPressed: () =>
                                unawaited(_showSizes(anchor, controller)),
                          ),
                        ),
                      for (final option in _mainTabs)
                        _OpenKey(
                          label: _tabLabel(option, controller),
                          icon: option != edit.tab
                              ? _tabIcon(option, controller)
                              : left
                              ? Icons.chevron_left
                              : Icons.chevron_right,
                          open: option == edit.tab,
                          onPressed: () =>
                              edit.open(option == edit.tab ? null : option),
                        ),
                      _OthersKey(controller),
                    ],
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// Tools for the edit, beside the strips or, as an [overlay], over the lower
/// part of a narrow window.
class LayoutPanel extends StatelessWidget {
  final MixerController controller;
  final LayoutGestures gestures;

  /// Begins to carry a channel from the panel to the strips.
  final LayoutDrag? Function(MixerChannel channel, Offset at) onCarry;
  final PieceDrop pieces;
  final bool overlay;
  final double? height;

  /// The edit bar, where the panel holds it, in a column as wide as the
  /// sidebar it was in and on the same edge.
  final Widget? toolbar;
  final double toolbarWidth;
  final bool toolbarLeft;

  /// Why a key of the bars does nothing here.
  final Map<BarItem, String> unavailable;

  /// Keys this mixer has no use for. They keep their place in the layout.
  final Set<BarItem> absent;

  /// Opens the names of all channels.
  final VoidCallback onNames;

  const LayoutPanel({
    super.key,
    required this.controller,
    required this.gestures,
    required this.onCarry,
    required this.pieces,
    this.overlay = false,
    this.height,
    this.toolbar,
    this.toolbarWidth = 0,
    this.toolbarLeft = false,
    this.unavailable = const {},
    this.absent = const {},
    required this.onNames,
  });

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final edit = controller.edit;
    final tab = edit.tab ?? edit.lastTab;
    Widget choice(EditTab option) => Expanded(
      child: _Tile(
        label: _tabLabel(option, controller),
        height: AppDesign.controlHeight,
        caption: _tabLabel(option, controller),
        selected: option == edit.tab,
        // A tap on the open one closes it.
        onTap: () => edit.open(option == edit.tab ? null : option),
        child: Icon(
          option == edit.tab ? Icons.expand_more : _tabIcon(option, controller),
          size: AppDesign.iconSize,
        ),
      ),
    );
    final body = InlineFeedbackScope(
      key: gestures.away,
      expand: true,
      builder: (context) => SingleChildScrollView(
        key: PageStorageKey(('layout-panel', tab)),
        controller: gestures.panelList,
        padding: EdgeInsets.fromLTRB(
          AppDesign.spaceSm,
          // The tabs over it have a gap of their own.
          overlay ? AppDesign.spaceXs : AppDesign.spaceSm,
          AppDesign.spaceSm,
          AppDesign.spaceLg,
        ),
        child: switch (tab) {
          EditTab.strips => _StripsTab(controller),
          EditTab.channels when controller.pageLayout != null => _PiecesTab(
            controller,
            gestures,
            pieces,
          ),
          EditTab.channels => _ChannelsTab(controller, gestures, onCarry),
          EditTab.pages => _PagesTab(controller, gestures, absent, onNames),
          EditTab.bars => _BarsTab(controller, gestures, unavailable, absent),
          EditTab.buttons => _ButtonsTab(controller, gestures),
        },
      ),
    );
    if (toolbar case final toolbar?) {
      final column = LayoutEditColumn(
        controller: controller,
        toolbar: toolbar,
        width: toolbarWidth,
        left: toolbarLeft,
      );
      return Material(
        color: palette.processingPanel,
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (toolbarLeft) column,
            Expanded(child: body),
            if (!toolbarLeft) column,
          ],
        ),
      );
    }
    return Material(
      color: palette.processingPanel,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          if (overlay)
            Container(
              height: LayoutPanelMetrics.tabsHeight,
              padding: const EdgeInsets.all(AppDesign.spaceXs),
              child: Row(
                spacing: AppDesign.spaceXs,
                children: [
                  for (final option in _mainTabs) choice(option),
                  Expanded(
                    child: Builder(
                      builder: (anchor) {
                        final other = _otherTab(edit);
                        final name = other == null
                            ? 'More'
                            : _tabLabel(other, controller);
                        return _Tile(
                          label: other == null ? name : 'More, $name',
                          height: AppDesign.controlHeight,
                          caption: name,
                          selected: other != null,
                          onTap: () => _showOthers(anchor, controller),
                          child: const Icon(
                            Icons.more_vert,
                            size: AppDesign.iconSize,
                          ),
                        );
                      },
                    ),
                  ),
                ],
              ),
            ),
          if (overlay) ...[
            // Closed, only the tabs are there.
            if (edit.tab != null) SizedBox(height: height, child: body),
          ] else
            Expanded(child: body),
        ],
      ),
    );
  }
}

/// Marks the open one of some keys, in the [Stack] of its key.
class _KeyOutline extends StatelessWidget {
  const _KeyOutline();

  /// Of the painted key, which is lower than its touch target.
  static const _air = (AppDesign.touchTarget - AppDesign.keyRegularHeight) / 2;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Positioned.fill(
      top: _air,
      bottom: _air,
      child: IgnorePointer(
        child: DecoratedBox(
          decoration: BoxDecoration(
            borderRadius: AppDesign.actionCorners,
            border: Border.all(color: p.selectedLine, width: p.selectedWidth),
          ),
        ),
      ),
    );
  }
}

/// The parts that have no key of their own. It names the open one.
class _OthersKey extends StatelessWidget {
  final MixerController controller;
  const _OthersKey(this.controller);

  @override
  Widget build(BuildContext context) {
    final other = _otherTab(controller.edit);
    return Builder(
      builder: (anchor) => _OpenKey(
        label: other == null ? 'More' : _tabLabel(other, controller),
        icon: Icons.more_vert,
        open: other != null,
        onPressed: () => _showOthers(anchor, controller),
      ),
    );
  }
}

/// Opens a part of the panel. The open one has an outline, as nothing is
/// switched on by it.
class _OpenKey extends StatelessWidget {
  final String label;
  final IconData icon;
  final bool open;
  final VoidCallback onPressed;
  const _OpenKey({
    required this.label,
    required this.icon,
    required this.open,
    required this.onPressed,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return MergeSemantics(
      child: Semantics(
        selected: open,
        child: Stack(
          children: [
            ConsoleKey(
              label: label,
              icon: icon,
              foreground: open ? p.text : p.mutedText,
              expand: true,
              horizontalPadding: AppDesign.spaceXs,
              onPressed: onPressed,
            ),
            if (open) const _KeyOutline(),
          ],
        ),
      ),
    );
  }
}

/// A picture to tap. An outline marks the one choice of a group that is
/// [selected]. A part that can be [on] or off is plain while on; off, it is
/// dimmed and struck through. [label] is spoken, and shown on hold.
class _Tile extends StatelessWidget {
  final String label;
  final Widget child;
  final bool selected;
  final bool? on;
  final String? caption;
  final String? reason;

  /// Something to know about a part that is on. Marks the picture.
  final String? note;

  /// Can still be moved, but does nothing on this mixer or device.
  final bool dim;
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
    this.dim = false,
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
    final faded = !enabled || off || dim;
    final color = faded && p.isLight ? p.disabledText : p.text;
    return Semantics(
      button: true,
      excludeSemantics: true,
      enabled: enabled,
      selected: selected,
      toggled: on,
      label: name,
      onTap: enabled ? onTap : null,
      child: Material(
        color: selected
            ? p.keyFill
            : off || !enabled
            ? Colors.transparent
            : p.keyFill,
        clipBehavior: Clip.antiAlias,
        shape: RoundedRectangleBorder(
          borderRadius: AppDesign.actionCorners,
          side: BorderSide(
            color: selected ? p.selectedLine : p.keyBorder,
            width: selected ? p.selectedWidth : 1,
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
                    opacity: faded ? p.dimmed(.4) : 1,
                    child: _face(p, color),
                  ),
                ),
                if (enabled && (off || note != null))
                  Positioned(
                    top: AppDesign.spaceXs / 2,
                    right: AppDesign.spaceXs / 2,
                    child: Icon(
                      off ? Icons.visibility_off : Icons.warning_amber,
                      size: AppDesign.caption,
                      color: off ? p.mutedText : p.amber,
                    ),
                  ),
              ],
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
            child: Center(child: child),
          ),
        ),
      ),
      if (caption case final caption?)
        Container(
          width: double.infinity,
          color: foot,
          padding: EdgeInsets.fromLTRB(
            padding.left,
            AppDesign.spaceXs / 2,
            padding.right,
            AppDesign.spaceXs,
          ),
          child: ConsoleFitText(
            [caption],
            leastSize: AppDesign.microText,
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

/// A tile with a picture and a name.
const _tallTile = AppDesign.controlHeight + AppDesign.spaceLg;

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
      // Only what makes way for a held one slides.
      final still = _held == null || MediaQuery.disableAnimationsOf(context);
      Widget slot(int index, String key) {
        final held = key == _held;
        final at = held ? _at : _place(index);
        return AnimatedPositioned(
          key: ValueKey(key),
          duration: held || still ? Duration.zero : ConsoleMotion.press,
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
                ? LiftedCard(by: widget.gestures.raise, child: widget.tile(key))
                : widget.tile(key),
          ),
        );
      }

      return SizedBox(
        height: math.max(0, rows * (widget.height + _tileGap) - _tileGap),
        child: Stack(
          clipBehavior: Clip.none,
          children: [
            if (widget.keys.indexOf(_held ?? '') case final index
                when index >= 0)
              Positioned(
                left: _place(index).dx,
                top: _place(index).dy,
                width: _width,
                height: widget.height,
                child: const EmptySlot(),
              ),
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

/// A channel under the pointer while it is over the panel. [icon] tells what
/// letting go of it there does.
class CarriedTile extends StatelessWidget {
  final MixerChannel channel;
  final IconData? icon;
  const CarriedTile(this.channel, {super.key, this.icon});

  @override
  Widget build(BuildContext context) =>
      _ChannelTile(channel, icon: icon, onTap: () {});
}

class _ChannelTile extends StatelessWidget {
  final MixerChannel channel;
  final bool? on;
  final bool selected;
  final IconData? icon;
  final String? label;
  final VoidCallback onTap;
  const _ChannelTile(
    this.channel, {
    required this.onTap,
    this.on,
    this.selected = false,
    this.icon,
    this.label,
  });

  bool get _drawn => icon != null || channel.spacer || channel.showsArtwork;

  @override
  Widget build(BuildContext context) => _Tile(
    label: label ?? channel.name,
    height: _tallTile,
    on: on,
    selected: selected,
    // Without a name of its own, the picture says all.
    caption: !channel.named && !_drawn ? null : channel.name,
    foot: mixerTapeColor(ConsolePalette.of(context), channel),
    onTap: onTap,
    child: icon != null || channel.spacer
        ? Icon(icon ?? Icons.space_bar, size: AppDesign.iconSize)
        : channel.showsArtwork
        ? SizedBox.square(
            dimension: AppDesign.space2xl,
            child: ChannelIconArtwork(channel.icon),
          )
        : Text(
            channel.showsNumber ? channel.number : channel.name,
            maxLines: 2,
            textAlign: TextAlign.center,
            overflow: TextOverflow.ellipsis,
            style: AppDesign.type(
              AppDesign.controlLabel,
              weight: FontWeight.w600,
            ),
          ),
  );
}

/// Parts of the panel under each other.
class _Groups extends StatelessWidget {
  final List<Widget> children;
  const _Groups(this.children);

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    spacing: AppDesign.spaceMd,
    children: children,
  );
}

/// The surface of what belongs together.
class _GroupSurface extends StatelessWidget {
  final Widget? child;
  const _GroupSurface({this.child});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    // Not clipped, as a tile is carried out of it.
    return DecoratedBox(
      decoration: BoxDecoration(
        color: p.well,
        borderRadius: ConsoleSections.corners,
        border: Border.all(color: p.panelLine),
      ),
      child: child,
    );
  }
}

/// What belongs together, on a surface of its own under its name.
class _Group extends StatelessWidget {
  final String label;
  final List<Widget> actions;
  final List<Widget> children;
  const _Group(this.label, {this.actions = const [], required this.children});

  static const inset = AppDesign.spaceSm;

  @override
  Widget build(BuildContext context) => _GroupSurface(
    child: Padding(
      padding: const EdgeInsets.fromLTRB(inset, 0, inset, inset),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _Heading(label, actions: actions),
          Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: _tileGap,
            children: children,
          ),
        ],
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

/// Something beside a [ConsoleLinkRow], over the panel. It follows the edit.
Future<void> _showBeside(
  BuildContext anchor,
  MixerController controller,
  String title,
  List<Widget> Function(BuildContext popup) children,
) => showAnchoredPopover<void>(
  label: title,
  anchor,
  (_) => ListenableBuilder(
    listenable: controller,
    builder: (popup, _) => SingleChildScrollView(
      primary: false,
      padding: AppDesign.panelPadding,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: _tileGap,
        children: [ConsolePopoverTitle(title), ...children(popup)],
      ),
    ),
  ),
);

Widget _action(String label, IconData icon, VoidCallback? onTap) =>
    ConsoleIconButton(
      label: label,
      onPressed: onTap,
      child: Icon(icon, size: AppDesign.iconSize),
    );
