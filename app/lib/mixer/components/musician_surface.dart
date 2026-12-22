import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../../widgets/inline_feedback.dart';
import '../controller.dart';
import '../musician_layout.dart';
import 'fader.dart';
import 'layer_action_review.dart';
import 'musician_grid.dart';
import 'musician_target_fader.dart';
import 'toggle.dart';

/// Render saved positions even when the mix has changed. A different strip
/// must never fill an unavailable slot.
class MusicianSurfaceView extends StatefulWidget {
  final MixerController controller;
  final MusicianLayout layout;
  const MusicianSurfaceView({super.key, required this.controller, required this.layout});

  @override
  State<MusicianSurfaceView> createState() => _MusicianSurfaceState();
}

class _MusicianSurfaceState extends State<MusicianSurfaceView> {
  final _pointers = <int, int>{};
  bool _reviewing = false;
  Object? _inspected;

  @override
  void initState() {
    super.initState();
    _inspect();
  }

  @override
  void didUpdateWidget(MusicianSurfaceView oldWidget) {
    super.didUpdateWidget(oldWidget);
    _inspect();
  }

  void _inspect() {
    final owner = widget.controller.musicianTargetsContext;
    if (owner == _inspected) return;
    _inspected = owner;
    if (owner == null || !widget.layout.tiles.any((t) =>
        t.control == MusicianControl.level && t.mix != 'main')) {
      return;
    }
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && widget.controller.musicianTargetsContext == owner) {
        unawaited(widget.controller.inspectMusicianTargets());
      }
    });
  }

  Future<void> _review(int index, MusicianHandle handle, String focus) async {
    if (_reviewing || _pointers.length > 1 || _pointers.values.any((i) => i != index)) return;
    _reviewing = true;
    try {
      await showLayerActionReview(
        context,
        handle,
        widget.controller.musicianMixName('main'),
        focus,
        () => mounted && widget.layout.tiles.contains(handle.tile),
      );
    } finally {
      _reviewing = false;
    }
  }

  @override
  Widget build(BuildContext context) => InlineFeedbackScope(
    expand: true,
    builder: (context) => MusicianGrid(
      layout: widget.layout,
      builder: (index, _) {
        final tile = widget.layout.tiles[index];
        final controller = widget.controller;
        Widget track(Object identity, Widget child) => Listener(
          key: ValueKey(identity),
          onPointerDown: (e) => _pointers[e.pointer] = index,
          onPointerUp: (e) => _pointers.remove(e.pointer),
          onPointerCancel: (e) => _pointers.remove(e.pointer),
          child: child,
        );
        if (controller.isMusicianTarget(tile)) {
          return track(
            (controller.activeLayer.id, controller.musicianTargetsContext, tile),
            MusicianTargetFader(
              controller: controller,
              tile: tile,
              available: () => mounted && !_reviewing,
            ),
          );
        }
        final handle = controller.musicianHandle(tile);
        final channel = handle?.channel;
        final mix = controller.musicianMixName(tile.mix);
        final p = ConsolePalette.of(context);
        final name = tile.strip == null ? mix : controller.musicianStripName(tile.strip!);
        final active = controller.musicianMix == tile.mix;
        final title = tile.actionTitle(name, controller.musicianStripName);
        final main = controller.musicianMixName('main');
        final steps = tile.actions.length;
        final focus = tile.strip == null ? mix : '$mix · $name';
        final blocked = handle == null;
        final hint = blocked
            ? active
                  ? 'Unavailable'
                  : mix
            : tile.control == MusicianControl.mute
            ? 'CH MUTE'
            : steps > 0
            ? tile.actionCaption(main)
            : focus;
        void run(bool Function() action) {
          if (_reviewing || _pointers.isNotEmpty && _pointers.values.first != index) return;
          if (!action()) InlineFeedbackScope.show(context, 'Control changed. Check the mix.');
        }

        Widget card({
          required IconData icon,
          required Color ink,
          required Color surface,
          bool selected = false,
          String? semantics,
          VoidCallback? onTap,
          VoidCallback? onHold,
        }) => Semantics(
          button: true,
          selected: selected,
          enabled: !blocked,
          label: semantics ??
              (tile.singleLevel && !blocked ? '$main, $title, $hint' : '$title, $hint'),
          child: Material(
            clipBehavior: Clip.antiAlias,
            shape: RoundedRectangleBorder(
              side: BorderSide(color: selected ? ink : p.lineCtl),
              borderRadius: AppDesign.radius,
            ),
            color: surface,
            child: InkWell(
              onLongPress: onHold,
              onTap: handle == null
                  ? null
                  : onTap ??
                        (steps > 0
                            ? () => _review(index, handle, focus)
                            : () => run(handle.press)),
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 4),
                child: ExcludeSemantics(
                  child: Column(
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: [
                      if (tile.singleLevel && !blocked)
                        MusicianLabel(main, secondary: true, color: ink)
                      else
                        Icon(icon, size: 21, color: ink),
                      MusicianLabel(title, color: ink),
                      MusicianLabel(hint, secondary: true, color: ink),
                    ],
                  ),
                ),
              ),
            ),
          ),
        );

        Widget content() {
          if (handle == null) {
            return card(icon: Icons.lock_outline, ink: p.mutedText, surface: p.panel);
          }
          if (tile.control == MusicianControl.shortcut) {
            final selected = steps == 0 && active && (channel == null || channel.selected);
            return card(
              icon: steps > 0 ? Icons.playlist_play : Icons.call_made,
              ink: selected ? p.accent : p.bus,
              surface: selected ? p.selectionFill : p.chip,
              selected: selected,
            );
          }
          final ch = channel!.channel!;
          if (tile.control == MusicianControl.mute) {
            final locked = controller.muteLocked(channel);
            return ValueListenableBuilder<bool>(
              valueListenable: controller.muteNoteOf(ch, false),
              builder: (_, muted, _) => card(
                icon: locked
                    ? Icons.lock
                    : muted
                    ? Icons.volume_off_outlined
                    : Icons.volume_up_outlined,
                onTap: locked ? () => showMuteLocked(context) : null,
                onHold: () => switchMuteLock(context, controller, channel),
                ink: muted ? p.onDanger : p.text,
                surface: muted ? p.mute : p.chip,
                selected: muted,
                semantics: '$name, ${muted ? 'unmute' : 'mute'} channel in all mixes${locked ? ', locked' : ''}',
              ),
            );
          }
          return ValueListenableBuilder<double>(
            valueListenable: controller.faderNoteOf(ch, false),
            builder: (_, value, _) {
              final live = handle.channel;
              if (live == null || !value.isFinite) {
                return Center(child: Icon(Icons.lock_outline, color: p.mutedText));
              }
              return DecoratedBox(
                decoration: BoxDecoration(
                  color: p.panel,
                  borderRadius: AppDesign.radius,
                  border: Border.all(color: live.selected ? p.accent : p.line),
                ),
                child: Padding(
                  padding: const EdgeInsets.all(4),
                  child: Column(
                    children: [
                      MusicianLabel(name, color: live.selected ? p.accent : p.text),
                      MusicianLabel(mix, secondary: true),
                      Expanded(
                        child: Center(
                          child: ConstrainedBox(
                            constraints: const BoxConstraints(maxWidth: 132),
                            child: MixerFader(
                              compact: true,
                              channel: live,
                              onPosition: (v) => run(() => handle.move(v)),
                              onSelect: () => run(handle.select),
                              onUnity: null,
                            ),
                          ),
                        ),
                      ),
                      MusicianLabel(live.levelLabel, secondary: true, color: p.text),
                    ],
                  ),
                ),
              );
            },
          );
        }

        return track(handle?.revision ?? tile, content());
      },
    ),
  );
}
