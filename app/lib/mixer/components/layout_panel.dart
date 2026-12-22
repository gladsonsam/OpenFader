import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import '../../widgets/channel_symbol.dart';
import '../../widgets/inline_feedback.dart';
import '../controller.dart';
import '../mixer_layers.dart';
import '../strip_layout.dart';
import '../surface_layout.dart';
import 'arrange_musician.dart';
import 'layout_pictures.dart';
import 'nameplate.dart';

part 'layout_panel_strips.dart';
part 'layout_panel_pages.dart';

abstract final class LayoutPanelMetrics {
  static const tabsHeight = AppDesign.controlHeight + 2 * AppDesign.spaceXs;
  static const width = AppDesign.touchTarget * 7;

  /// Share of a narrow window the open panel covers.
  static const coverage = .52;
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
    return ConsoleControlBar(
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
            onPressed: _saving ? null : edit.cancel,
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
                tone: _failed ? ConsoleTextTone.danger : ConsoleTextTone.normal,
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
    );
  }
}

/// Tools for the edit. Beside the strips it is always open; [overlay] is the
/// form for a narrow window, where a tab opens and closes it.
class LayoutPanel extends StatelessWidget {
  final MixerController controller;
  final bool overlay;
  final double? height;
  const LayoutPanel({
    super.key,
    required this.controller,
    this.overlay = false,
    this.height,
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
                on: option == tab,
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
                EditTab.channels => _ChannelsTab(controller),
                EditTab.pages => _PagesTab(controller),
                EditTab.sidebar => _SidebarTab(controller),
              },
            ),
          );
    return Material(
      color: palette.processingPanel,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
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

/// A picture to tap. Lit while [on], dimmed while off, and plain when it is
/// only an action. [label] is spoken and shown on hold.
class _Tile extends StatelessWidget {
  final String label;
  final Widget child;
  final bool? on;
  final String? caption;
  final String? reason;
  final double height;
  final Color? foot;
  final EdgeInsets padding;
  final VoidCallback? onTap;
  const _Tile({
    required this.label,
    required this.child,
    required this.onTap,
    this.on,
    this.caption,
    this.reason,
    this.height = AppDesign.controlHeight,
    this.foot,
    this.padding = const EdgeInsets.all(AppDesign.spaceXs),
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final lit = on ?? false;
    final enabled = onTap != null && reason == null;
    final name = reason == null ? label : '$label. $reason';
    final color = lit ? p.accent : p.text;
    return Semantics(
      button: true,
      excludeSemantics: true,
      enabled: enabled,
      toggled: on,
      label: name,
      onTap: enabled ? onTap : null,
      child: Tooltip(
        message: name,
        child: Material(
          color: lit ? p.processingSelected : p.panel,
          clipBehavior: Clip.antiAlias,
          shape: RoundedRectangleBorder(
            borderRadius: AppDesign.actionCorners,
            side: BorderSide(
              color: lit ? p.accent : p.line,
              width: lit ? 1.5 : 1,
            ),
          ),
          child: InkWell(
            onTap: enabled ? onTap : null,
            child: SizedBox(
              height: height,
              child: Opacity(
                opacity: !enabled
                    ? .25
                    : on == false
                    ? .5
                    : 1,
                child: Column(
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
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Equal tiles, as many in a row as fit at [least] points each.
class _Tiles extends StatelessWidget {
  final double least;
  final List<Widget> children;
  const _Tiles({required this.least, required this.children});

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      const gap = AppDesign.spaceSm;
      final columns = ((box.maxWidth + gap) / (least + gap)).floor().clamp(
        1,
        99,
      );
      final width = (box.maxWidth - gap * (columns - 1)) / columns;
      return Wrap(
        spacing: gap,
        runSpacing: gap,
        children: [
          for (final child in children)
            SizedBox(width: width.floorToDouble(), child: child),
        ],
      );
    },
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

/// Icon buttons in one row, spread over the width.
class _Actions extends StatelessWidget {
  final List<Widget> children;
  const _Actions(this.children);

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceXs),
    child: Row(
      mainAxisAlignment: MainAxisAlignment.spaceBetween,
      children: children,
    ),
  );
}

Widget _action(String label, IconData icon, VoidCallback? onTap) =>
    ConsoleIconButton(
      label: label,
      filled: true,
      onPressed: onTap,
      child: Opacity(
        opacity: onTap == null ? .3 : 1,
        child: Icon(icon, size: AppDesign.iconSize),
      ),
    );

const _gap = SizedBox(height: AppDesign.spaceLg);
