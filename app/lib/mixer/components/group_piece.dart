import 'dart:async';

import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import '../controller.dart';
import '../design.dart';
import '../musician_layout.dart';
import 'fader.dart';
import 'musician_label.dart';
import 'toggle.dart';

/// One fader and one mute for several channels, in the mix that is open.
class GroupPiece extends StatefulWidget {
  final MixerController controller;
  final MusicianTile tile;
  const GroupPiece({super.key, required this.controller, required this.tile});

  @override
  State<GroupPiece> createState() => _GroupPieceState();
}

class _GroupPieceState extends State<GroupPiece> {
  static const _silent = AlwaysStoppedAnimation(0.0);

  MixerController get controller => widget.controller;
  final _levels = <ValueListenable<double>>[];
  late GroupFader _group;
  bool _checking = false;

  @override
  void initState() {
    super.initState();
    _follow();
  }

  @override
  void didUpdateWidget(GroupPiece oldWidget) {
    super.didUpdateWidget(oldWidget);
    _follow();
  }

  @override
  void dispose() {
    _leave();
    super.dispose();
  }

  void _leave() {
    for (final level in _levels) {
      level.removeListener(_moved);
    }
    _levels.clear();
  }

  /// The mix, the links and the channels can all be others than before.
  void _follow() {
    _leave();
    _group = controller.groupFader(widget.tile);
    for (final channel in _group.channels) {
      _levels.add(
        controller.store.mixerFaderOf(channel.channel!)..addListener(_moved),
      );
    }
    _moved();
  }

  /// Looks once after all levels of this frame are in.
  void _moved() {
    if (_checking) return;
    _checking = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _checking = false;
      if (mounted) _group.check();
    });
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final store = controller.store;
    final group = _group;
    final name = controller.groupName(widget.tile);
    final channels = group.channels;
    return ListenableBuilder(
      listenable: Listenable.merge([
        for (final channel in channels) ...[
          store.controlReadyNote(channel.channel!),
          store.muteOf(channel.channel!),
        ],
      ]),
      builder: (context, _) {
        final waiting = group.waiting, canMove = group.canMove;
        final muted = group.muted;
        final channel = MixerChannel(
          key: 'group:${group.key}',
          name: name,
          number: '${channels.length}',
          channel: null,
          artwork: -1,
          fader: group.level.value,
          pan: 0,
          muted: muted,
          solo: false,
          selected: false,
          master: false,
          meter: _silent,
          params: const {},
        );
        return DecoratedBox(
          position: DecorationPosition.foreground,
          decoration: BoxDecoration(
            borderRadius: AppDesign.radius,
            border: Border.all(color: p.panelLine),
          ),
          child: ClipRRect(
            borderRadius: AppDesign.radius,
            child: ColoredBox(
              color: p.panel,
              child: LayoutBuilder(
                builder: (context, box) => Column(
                  children: [
                    // The fader keeps its travel before it gets a key.
                    if (group.offersMute &&
                        box.maxHeight >= AppDesign.touchTarget * 5)
                      Padding(
                        padding: const EdgeInsets.fromLTRB(
                          AppDesign.spaceXs,
                          AppDesign.spaceXs,
                          AppDesign.spaceXs,
                          0,
                        ),
                        child: SizedBox(
                          width: double.infinity,
                          height: AppDesign.touchTarget,
                          child: MixerToggle(
                            label: 'Mute',
                            initial: 'M',
                            channelName: name,
                            on: muted,
                            unavailableReason: group.canMute
                                ? null
                                : 'Mute unavailable',
                            activeColor: p.mute,
                            activeForeground: p.onDanger,
                            onPressed: group.canMute ? group.toggleMute : null,
                          ),
                        ),
                      ),
                    Expanded(
                      child: Padding(
                        padding: const EdgeInsets.all(AppDesign.spaceXs),
                        child: waiting
                            ? const LevelLoading()
                            : ExcludeSemantics(
                                excluding: !canMove,
                                child: IgnorePointer(
                                  ignoring: !canMove,
                                  child: Opacity(
                                    opacity: canMove
                                        ? 1
                                        : AppDesign.lastKnownOpacity,
                                    child: _fader(box, group, channel),
                                  ),
                                ),
                              ),
                      ),
                    ),
                    MusicianName(name),
                    if (store.sendsOnFaders)
                      MusicianLabel(store.masterName, secondary: true),
                    const SizedBox(height: AppDesign.spaceXs),
                  ],
                ),
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _fader(BoxConstraints box, GroupFader group, MixerChannel channel) =>
      RepaintBoundary(
        child: MixerFader(
          // A finger never goes on in another mix.
          key: ValueKey(group.key),
          channel: channel,
          level: group.level,
          showMeter: false,
          compact: box.maxWidth < AppDesign.touchTarget * 3,
          beginPositionEdit: group.beginPosition,
          beginFine: group.beginFine,
          onPosition: group.step,
          onSelect: () {},
          onHeldChanged: group.held,
          onUnity: group.reset,
        ),
      );
}

/// The channels of a group as keys to turn on and off. Gives them when closed.
Future<List<String>> chooseGroupMembers(
  BuildContext anchor,
  MixerController controller,
  List<String> members,
) async {
  final chosen = [...members];
  final channels = [
    for (final channel in controller.pageOptions)
      if (channel.channel != null && !channel.master) channel,
  ];
  // A linked channel is the strip of its pair.
  String stripOf(String key) => controller.pieceStrip(key)?.key ?? key;
  await showAnchoredPopover<void>(
    anchor,
    (_) => SingleChildScrollView(
      primary: false,
      child: Padding(
        padding: const EdgeInsets.all(AppDesign.spaceSm),
        child: StatefulBuilder(
          builder: (context, setState) => LayoutBuilder(
            builder: (context, box) {
              const columns = 3;
              final width =
                  (box.maxWidth - AppDesign.spaceSm * (columns - 1)) / columns;
              return Wrap(
                spacing: AppDesign.spaceSm,
                runSpacing: AppDesign.spaceSm,
                children: [
                  for (final channel in channels)
                    SizedBox(
                      width: width,
                      child: ConsoleKey(
                        label: channel.name,
                        toggle: true,
                        on: chosen.any((key) => stripOf(key) == channel.key),
                        tone: ConsoleKeyTone.accent,
                        expand: true,
                        horizontalPadding: AppDesign.spaceXs,
                        height: AppDesign.touchTarget,
                        onPressed: () => setState(() {
                          final before = chosen.length;
                          chosen.removeWhere(
                            (key) => stripOf(key) == channel.key,
                          );
                          // The last one stays: a group is never empty.
                          if (chosen.isEmpty) {
                            chosen.add(channel.key);
                          } else if (chosen.length == before &&
                              before < MusicianLayout.maxActions) {
                            chosen.add(channel.key);
                          }
                        }),
                      ),
                    ),
                ],
              );
            },
          ),
        ),
      ),
    ),
  );
  return List.unmodifiable(chosen);
}
