import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../core/musician_target.dart';
import '../../ui/console.dart';
import '../../widgets/inline_feedback.dart';
import '../controller.dart';
import '../musician_layout.dart';
import 'fader.dart';
import 'hold_to_edit.dart';
import 'musician_label.dart';

/// This tile controls one send, even while another mix is selected. The
/// moving cap is a preview. Only release can commit a single verified value.
class MusicianTargetFader extends StatefulWidget {
  final MixerController controller;
  final MusicianTile tile;
  final bool Function() available;
  const MusicianTargetFader({
    super.key,
    required this.controller,
    required this.tile,
    required this.available,
  });

  @override
  State<MusicianTargetFader> createState() => _TargetFaderState();
}

class _TargetFaderState extends State<MusicianTargetFader> {
  MusicianTargetGesture? _move;
  bool _touch = false, _changed = false, _allowed = false;
  ModalRoute<dynamic>? _route;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _route = ModalRoute.of(context);
  }

  bool get _current =>
      mounted && _route?.isCurrent != false && widget.available();

  void _begin() {
    _touch = true;
    _changed = false;
    _allowed = false;
    _move?.cancel();
    _move = widget.controller.beginTarget(widget.tile, () => _current);
  }

  void _preview(double position) {
    if (!_touch) return;
    _changed = true;
    _allowed = _move?.offer(position) == true;
  }

  void _adjust(MusicianTargetLevel level, bool up) {
    if (_touch ||
        !_current ||
        level.pending ||
        widget.controller.targetNote(widget.tile).value != level) {
      return;
    }
    final point = up ? level.higher : level.lower;
    if (point == null) return;
    _begin();
    _preview(point.position);
    _end(true);
  }

  void _end(bool lifted) {
    _touch = false;
    final move = _move;
    _move = null;
    if (!lifted || !_changed || !_current) {
      move?.cancel();
      return;
    }
    if (move == null || !_allowed) {
      move?.cancel();
      InlineFeedbackScope.show(context, 'Level unavailable');
      return;
    }
    final clear = InlineFeedbackScope.clearOnSuccess(context);
    unawaited(
      move.release().then((reason) {
        if (!mounted || !_current) return;
        if (reason != null) {
          InlineFeedbackScope.show(context, reason);
        } else {
          clear();
        }
      }),
    );
  }

  @override
  void dispose() {
    _move?.cancel();
    super.dispose();
  }

  String _label(double db, MusicianTargetProfile profile) {
    if (db == profile.offDb) return 'Off';
    final text = db.toStringAsFixed(2).replaceFirst(RegExp(r'\.?0+$'), '');
    return '${db > 0 ? '+' : ''}$text dB';
  }

  NativeFaderTrack _track(MusicianTargetLevel level) {
    final profile = level.profile;
    String? adjacent(MusicianDetent? next) {
      if (level.pending || next == null) return null;
      return _label(next.db, profile);
    }

    return (
      law: profile.law,
      value: _label(level.db, profile),
      higher: adjacent(level.higher),
      lower: adjacent(level.lower),
      adjust: (up) => _adjust(level, up),
      describe: (position) => _label(profile.nearest(position).db, profile),
    );
  }

  Future<void> _check() async {
    final controller = widget.controller, tile = widget.tile;
    if (controller.canRetryTarget(tile)) {
      await controller.inspectMusicianTargets();
    }
    if (!mounted || !_current) return;
    final reason = controller.targetUnavailable(tile);
    if (reason != null) InlineFeedbackScope.show(context, reason);
  }

  @override
  Widget build(BuildContext context) {
    final tile = widget.tile;
    final controller = widget.controller;
    final name = controller.musicianStripName(tile.strip!);
    final mix = controller.musicianMixName(tile.mix);
    final p = ConsolePalette.of(context);
    return ValueListenableBuilder<MusicianTargetLevel?>(
      valueListenable: controller.targetNote(tile),
      builder: (context, level, _) {
        final input = level == null
            ? null
            : controller.targetChannel(tile, level.position);
        final label = level == null ? null : _label(level.db, level.profile);
        final retry = input == null && controller.canRetryTarget(tile);
        final why = input == null
            ? controller.targetUnavailable(tile) ?? 'Send unavailable'
            : null;
        return DecoratedBox(
          decoration: BoxDecoration(
            color: p.panel,
            borderRadius: AppDesign.radius,
            border: Border.all(color: level?.pending == true ? p.bus : p.panelLine),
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
                      MusicianName(name, color: p.text),
                      MusicianLabel(mix, secondary: true, color: p.bus),
                    ]),
                  ),
                ),
                Expanded(
                  child: Center(
                    child: input == null && retry && controller.loadsTarget(tile)
                        ? const LevelLoading()
                        : input == null || level == null
                        ? ConsoleIconButton(
                            label: why ?? 'Level unavailable',
                            onPressed: _check,
                            child: Icon(
                              retry ? Icons.refresh : Icons.lock_outline,
                              color: p.mutedText,
                            ),
                          )
                        : ConstrainedBox(
                            constraints: const BoxConstraints(maxWidth: 132),
                            child: AbsorbPointer(
                              absorbing: level.pending,
                              child: MixerFader(
                                compact: true,
                                channel: input,
                                nativeTrack: _track(level),
                                showMeter: false,
                                onTouch: _begin,
                                onPosition: _preview,
                                onTouchEnd: _end,
                                onSelect: () {},
                                onUnity: null,
                              ),
                            ),
                          ),
                  ),
                ),
                // The travel comes first.
                if (box.maxHeight >= AppDesign.touchTarget * 4)
                SizedBox(
                  height: 16,
                  child: FittedBox(
                    fit: BoxFit.scaleDown,
                    child: MusicianLabel(
                      label ??
                          (!retry
                              ? 'Locked'
                              : controller.loadsTarget(tile)
                              ? 'Loading'
                              : 'Read'),
                      secondary: true,
                      color: level?.pending == true ? p.bus : p.text,
                    ),
                  ),
                ),
              ],
            )),
          ),
        );
      },
    );
  }
}
