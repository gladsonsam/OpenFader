import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../../widgets/inline_feedback.dart';
import '../controller.dart';
import '../page_layout.dart';
import 'button_face.dart';
import 'fader.dart';
import 'hold_to_edit.dart';
import 'layer_action_review.dart';
import 'piece_label.dart';
import 'send_piece.dart';
import 'toggle.dart';

/// Shared by the pieces of a page: one is changed at a time, and none while a
/// review is open.
class MixPieceGuard {
  final pointers = <int, PagePiece>{};
  bool reviewing = false;
}

/// What a button of a mix is called.
String _title(MixerController controller, PagePiece tile) => tile.actionTitle(
  tile.strip == null
      ? controller.musicianMixName(tile.mix)
      : controller.musicianStripName(tile.strip!),
  controller.musicianStripName,
);

/// What has to fit on a button of a mix. The line below its name can be cut.
ButtonWords mixPieceWords(MixerController controller, PagePiece tile) => (
  name: _title(controller, tile),
  line: '',
  picture: tile.control == PieceKind.mute,
);

/// A piece that belongs to one mix. A different strip must never fill the place
/// of one that is unavailable.
class MixPiece extends StatelessWidget {
  final MixerController controller;
  final PagePiece tile;
  final MixPieceGuard guard;

  /// For a button that is larger than a new one.
  final ButtonFit? fit;
  const MixPiece({
    super.key,
    this.fit,
    required this.controller,
    required this.tile,
    required this.guard,
  });

  Future<void> _review(
    BuildContext context,
    PieceHandle handle,
    String focus,
  ) async {
    if (guard.reviewing ||
        guard.pointers.length > 1 ||
        guard.pointers.values.any((held) => held != tile)) {
      return;
    }
    guard.reviewing = true;
    try {
      await showLayerActionReview(
        context,
        handle,
        controller.musicianMixName('main'),
        focus,
        () =>
            context.mounted &&
            controller.pageLayout?.tiles.contains(tile) == true,
      );
    } finally {
      guard.reviewing = false;
    }
  }

  @override
  Widget build(BuildContext context) => Builder(
      builder: (context) {
        Widget track(Object identity, Widget child) => Listener(
          key: ValueKey(identity),
          onPointerDown: (e) => guard.pointers[e.pointer] = tile,
          onPointerUp: (e) => guard.pointers.remove(e.pointer),
          onPointerCancel: (e) => guard.pointers.remove(e.pointer),
          child: child,
        );
        if (controller.isMusicianTarget(tile)) {
          return track(
            (controller.activeLayer.id, controller.musicianTargetsContext, tile),
            SendPiece(
              controller: controller,
              tile: tile,
              available: () => context.mounted && !guard.reviewing,
            ),
          );
        }
        final handle = controller.pieceHandle(tile);
        final channel = handle?.channel;
        final mix = controller.musicianMixName(tile.mix);
        final p = ConsolePalette.of(context);
        final name = tile.strip == null ? mix : controller.musicianStripName(tile.strip!);
        final active = controller.musicianMix == tile.mix;
        final title = _title(controller, tile);
        final main = controller.musicianMixName('main');
        final steps = tile.actions.length;
        final focus = tile.strip == null ? mix : '$mix · $name';
        final blocked = handle == null;
        final hint = tile.strip == null && steps == 0
            ? 'Mix'
            : blocked
            ? mix
            : tile.control == PieceKind.mute
            ? 'CH MUTE'
            : steps > 0
            ? tile.actionCaption(main)
            : focus;
        void run(bool Function() action) {
          if (guard.reviewing ||
              guard.pointers.isNotEmpty &&
                  guard.pointers.values.first != tile) {
            return;
          }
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
                            ? () => _review(context, handle, focus)
                            : () => run(handle.press)),
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
                child: ExcludeSemantics(
                  child: LayoutBuilder(
                    builder: (context, box) {
                      // A low one keeps the two lines that matter most: whether
                      // a channel is muted, or what a button does.
                      final low = box.maxHeight < AppDesign.touchTarget + AppDesign.spaceLg;
                      final mutes = tile.control == PieceKind.mute && !blocked;
                      final small = Column(
                        mainAxisAlignment: MainAxisAlignment.center,
                        children: [
                          if (!low && tile.singleLevel && !blocked)
                            PieceLabel(main, secondary: true, color: ink)
                          else if (!low || mutes)
                            Icon(icon, size: low ? AppDesign.removeIconSize : AppDesign.iconSize, color: ink),
                          if (!low || !mutes)
                            PieceLabel(hint, secondary: true, color: ink),
                          PieceLabel(title, color: ink),
                        ],
                      );
                      final fit = this.fit;
                      if (fit == null) return small;
                      return Center(
                        child: Padding(
                          padding: const EdgeInsets.symmetric(
                            horizontal: AppDesign.spaceXs,
                          ),
                          child: ButtonFace(
                            fit: fit,
                            height: box.maxHeight,
                            names: [title],
                            lines: [
                              if (tile.singleLevel && !blocked) '$main · $hint',
                              hint,
                            ],
                            pictured: tile.control == PieceKind.mute,
                            picture: (size) =>
                                Icon(icon, size: size.icon, color: ink),
                            color: ink,
                            small: small,
                          ),
                        ),
                      );
                    },
                  ),
                ),
              ),
            ),
          ),
        );

        Widget content() {
          if (handle == null && controller.loadsLevel(tile)) {
            return DecoratedBox(
              decoration: BoxDecoration(
                color: p.panel,
                borderRadius: AppDesign.radius,
                border: Border.all(color: p.panelLine),
              ),
              child: const LevelLoading(),
            );
          }
          if (handle == null) {
            // Its mix is not there at this moment.
            return card(
              icon: tile.control == PieceKind.mute
                  ? Icons.volume_up_outlined
                  : steps > 0
                  ? Icons.playlist_play
                  : Icons.call_made,
              ink: p.disabledText,
              surface: p.panel,
            );
          }
          if (tile.control == PieceKind.shortcut) {
            final selected = steps == 0 && active && (channel == null || channel.selected);
            return card(
              icon: steps > 0 ? Icons.playlist_play : Icons.call_made,
              ink: selected ? p.accent : p.bus,
              surface: selected ? p.selectionFill : p.chip,
              selected: selected,
            );
          }
          final ch = channel!.channel!;
          if (tile.control == PieceKind.mute) {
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
                return const LevelLoading();
              }
              return DecoratedBox(
                decoration: BoxDecoration(
                  color: p.panel,
                  borderRadius: AppDesign.radius,
                  border: Border.all(
                    color: live.selected ? p.selectedLine : p.panelLine,
                    width: live.selected ? p.selectedWidth : 1,
                  ),
                ),
                child: Padding(
                  padding: const EdgeInsets.all(AppDesign.spaceXs),
                  child: LayoutBuilder(builder: (context, box) => Column(
                    children: [
                      HoldToEdit(
                        controller: controller,
                        onEdit: () => controller.edit.beginAtPiece(tile),
                        child: ColoredBox(
                          color: p.panel,
                          child: Column(children: [
                            PieceName(name, color: live.selected ? p.accent : p.text),
                            PieceLabel(mix, secondary: true),
                          ]),
                        ),
                      ),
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
                      // The travel comes first.
                      if (box.maxHeight >= AppDesign.touchTarget * 4)
                        PieceLabel(live.levelLabel, secondary: true, color: p.text),
                    ],
                  )),
                ),
              );
            },
          );
        }

        return track(handle?.revision ?? tile, content());
      },
  );
}
