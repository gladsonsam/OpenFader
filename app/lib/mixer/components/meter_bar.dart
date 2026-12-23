// The levels of all channels in one row. A tap goes to a channel.
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/semantics.dart';
import 'package:material_ui/material_ui.dart';

import '../../screens/meters.dart' show BridgeTap, bridgeTopDb;
import '../../ui/console.dart';
import '../controller.dart';
import 'nameplate.dart' show mixerTapeColor;

class MeterBar extends StatefulWidget {
  static const height = AppDesign.touchTarget;
  final MixerController controller;
  final double tall;
  const MeterBar({super.key, required this.controller, this.tall = height});

  @override
  State<MeterBar> createState() => _MeterBarState();
}

class _MeterBarState extends State<MeterBar> {
  /// The lane under the pointer, by channel.
  final _held = ValueNotifier<int?>(null);

  /// Kept until something other than the selection changes.
  _Lanes? _lanes;
  Object? _lanesFrom;
  List<BridgeTap> _taps = const [];
  _Shown _shown = _Shown(const []);

  _Lanes _lanesFor(double width) {
    final height = widget.tall;
    final controller = widget.controller;
    final from = (controller, controller.contentRevision, width, height);
    final last = _lanes;
    if (last != null && _lanesFrom == from) return last;
    _lanesFrom = from;
    final channels = controller.meterLanes;
    _taps = [
      for (final channel in channels) controller.store.tapOf(channel.channel!),
    ];
    _shown.dispose();
    _shown = _Shown(_taps);
    return _lanes = _Lanes(channels, width, height);
  }

  @override
  void dispose() {
    _held.dispose();
    _shown.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final controller = widget.controller;
    final selected = controller.selected?.key;
    final locked = controller.edit.active;
    return Semantics(
      container: true,
      explicitChildNodes: true,
      label: 'Meters of all channels',
      child: SizedBox(
        height: widget.tall,
        width: double.infinity,
        child: ColoredBox(
          color: palette.page,
          child: LayoutBuilder(
            builder: (context, room) {
              final lanes = _lanesFor(room.maxWidth);
              // Holding the meters can replace them under the finger.
              void hold(int? channel) {
                if (mounted) _held.value = channel;
              }

              void point(PointerEvent event) =>
                  hold(lanes.at(event.localPosition));
              return IgnorePointer(
                ignoring: locked,
                child: MouseRegion(
                  cursor: SystemMouseCursors.click,
                  onExit: (_) => hold(null),
                  child: Listener(
                    behavior: HitTestBehavior.opaque,
                    onPointerHover: point,
                    onPointerDown: point,
                    onPointerMove: point,
                    onPointerCancel: (_) => hold(null),
                    onPointerUp: (event) {
                      final channel = lanes.at(event.localPosition);
                      hold(null);
                      if (mounted && channel != null) controller.goTo(channel);
                    },
                    child: Stack(
                      fit: StackFit.expand,
                      children: [
                        RepaintBoundary(
                          child: CustomPaint(
                            painter: _LanePainter(
                              lanes,
                              palette,
                              selected,
                              locked ? null : controller.goTo,
                            ),
                          ),
                        ),
                        RepaintBoundary(
                          child: CustomPaint(
                            painter: _LevelPainter(
                              lanes,
                              _taps,
                              palette,
                              _shown,
                            ),
                          ),
                        ),
                        ValueListenableBuilder(
                          valueListenable: _held,
                          builder: (context, held, _) =>
                              _Name(lanes: lanes, held: held),
                        ),
                      ],
                    ),
                  ),
                ),
              );
            },
          ),
        ),
      ),
    );
  }
}

/// Which channel it is, on the side the finger is not.
class _Name extends StatelessWidget {
  final _Lanes lanes;
  final int? held;
  const _Name({required this.lanes, required this.held});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final index = lanes.channels.indexWhere((c) => c.channel == held);
    if (held == null || index < 0) return const SizedBox.shrink();
    final channel = lanes.channels[index];
    return ExcludeSemantics(
      child: Align(
        alignment: index * 2 < lanes.channels.length
            ? Alignment.centerRight
            : Alignment.centerLeft,
        child: Container(
          constraints: BoxConstraints(maxWidth: lanes.width / 2),
          margin: const EdgeInsets.all(AppDesign.spaceXs),
          padding: AppDesign.controlPadding,
          decoration: BoxDecoration(
            color: palette.panel,
            borderRadius: AppDesign.actionCorners,
            border: Border.all(color: palette.keyBorder),
          ),
          child: ConsoleText(
            channel.name == channel.number || channel.name.isEmpty
                ? channel.number
                : '${channel.number}  ${channel.name}',
            weight: FontWeight.w600,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
      ),
    );
  }
}

/// Where each channel is. All of them fit, however narrow the screen.
class _Lanes {
  static const _edge = AppDesign.spaceXs;
  final List<MixerChannel> channels;
  final double width, height;
  late final double lane;
  late final List<double> _lefts;

  _Lanes(this.channels, this.width, this.height) {
    String family(MixerChannel channel) => channel.key.split('/').first;
    var gaps = 0;
    final before = [
      for (final (i, channel) in channels.indexed)
        i > 0 && family(channel) != family(channels[i - 1]) ? ++gaps : gaps,
    ];
    final room = width - _edge * 2;
    final gap = math.min(AppDesign.spaceSm, room / 4 / math.max(1, gaps));
    lane = math.max(0, room - gap * gaps) / math.max(1, channels.length);
    _lefts = [
      for (var i = 0; i < channels.length; i++)
        _edge + i * lane + before[i] * gap,
    ];
  }

  Rect slot(int index) =>
      Rect.fromLTWH(_lefts[index], 0, lane, height);

  /// The channel nearest to a point in the row.
  int? at(Offset point) {
    if (channels.isEmpty || point.dy < 0 || point.dy > height) {
      return null;
    }
    if (point.dx < 0 || point.dx > width) return null;
    var index = _lefts.lastIndexWhere((left) => left <= point.dx);
    if (index < 0) index = 0;
    if (index + 1 < _lefts.length &&
        _lefts[index + 1] - point.dx < point.dx - _lefts[index] - lane) {
      index++;
    }
    return channels[index].channel;
  }

  bool get numbered => lane >= AppDesign.space2xl;

  Rect column(int index) {
    final wide = math.min(lane * .7, AppDesign.spaceMd);
    final area = slot(index);
    return Rect.fromLTRB(
      area.center.dx - wide / 2,
      AppDesign.spaceXs,
      area.center.dx + wide / 2,
      height - AppDesign.spaceSm - (numbered ? AppDesign.spaceMd : 0),
    );
  }
}

/// What stays the same between levels: the wells, colors and numbers.
class _LanePainter extends CustomPainter {
  final _Lanes lanes;
  final ConsolePalette palette;
  final String? selected;
  final void Function(int channel)? open;
  _LanePainter(this.lanes, this.palette, this.selected, this.open);

  @override
  void paint(Canvas canvas, Size size) {
    for (final (i, channel) in lanes.channels.indexed) {
      final slot = lanes.slot(i), column = lanes.column(i);
      final selected = channel.key == this.selected;
      if (selected) {
        canvas.drawRect(slot, Paint()..color = palette.keyFill);
      }
      canvas.drawRect(
        column,
        Paint()..color = palette.groove(palette.well),
      );
      canvas.drawRect(
        Rect.fromLTRB(
          column.left,
          size.height - AppDesign.spaceXs - 2,
          column.right,
          size.height - AppDesign.spaceXs + 1,
        ),
        Paint()
          ..color = selected
              ? palette.accent
              : mixerTapeColor(palette, channel),
      );
      if (!lanes.numbered) continue;
      final text = TextPainter(
        text: TextSpan(
          text: channel.number,
          style: AppDesign.type(
            AppDesign.tickLabel,
            color: selected ? palette.text : palette.mutedText,
          ),
        ),
        maxLines: 1,
        textDirection: TextDirection.ltr,
      )..layout(maxWidth: lanes.lane);
      text.paint(
        canvas,
        Offset(slot.center.dx - text.width / 2, column.bottom + 1),
      );
      text.dispose();
    }
  }

  @override
  SemanticsBuilderCallback get semanticsBuilder =>
      (size) => [
        for (final (i, channel) in lanes.channels.indexed)
          CustomPainterSemantics(
            rect: lanes.slot(i),
            properties: SemanticsProperties(
              button: true,
              enabled: open != null,
              selected: channel.key == selected,
              label: 'Go to ${channel.number} ${channel.name}',
              textDirection: TextDirection.ltr,
              onTap: open == null ? null : () => open!(channel.channel!),
            ),
          ),
      ];

  @override
  bool shouldRepaint(_LanePainter old) =>
      old.lanes != lanes ||
      old.palette != palette ||
      old.selected != selected ||
      (old.open == null) != (open == null);
}

/// Says when the levels look different. The scale starts higher than that of
/// the Meters page, and noise below it paints nothing.
class _Shown extends ChangeNotifier {
  final _leave = <VoidCallback>[];
  _Shown(List<BridgeTap> taps) {
    for (final tap in taps) {
      _follow(tap.db, _seen);
      _follow(tap.peakDb, _seen);
      _follow(tap.clip, (on) => on);
    }
  }

  static double _seen(double db) =>
      db.isFinite ? math.max(_LevelPainter._floorDb, db) : double.infinity;

  /// Each value looks after itself, so a new one costs the same with any
  /// number of channels.
  void _follow<T>(ValueListenable<T> value, Object Function(T value) seen) {
    var last = seen(value.value);
    void look() {
      final now = seen(value.value);
      if (now == last) return;
      last = now;
      notifyListeners();
    }

    value.addListener(look);
    _leave.add(() => value.removeListener(look));
  }

  @override
  void dispose() {
    for (final leave in _leave) {
      leave();
    }
    super.dispose();
  }
}

/// All levels at once. The mixer's meter values say when to paint.
class _LevelPainter extends CustomPainter {
  static const _floorDb = -60.0;
  final _Lanes lanes;
  final List<BridgeTap> taps;
  final ConsolePalette palette;
  _LevelPainter(this.lanes, this.taps, this.palette, _Shown shown)
    : super(repaint: shown);

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint();
    for (final (i, tap) in taps.indexed) {
      final column = lanes.column(i);
      double y(double db) =>
          column.bottom -
          (db.clamp(_floorDb, bridgeTopDb) - _floorDb) /
              (bridgeTopDb - _floorDb) *
              column.height;
      final db = tap.db.value;
      // Without a measurement there is only the empty well.
      if (!db.isFinite) continue;
      for (final (low, high, color) in [
        (_floorDb, -12.0, palette.meterGreen),
        (-12.0, -6.0, palette.meterAmber),
        (-6.0, bridgeTopDb, palette.meterRed),
      ]) {
        if (db <= low) break;
        canvas.drawRect(
          Rect.fromLTRB(
            column.left,
            y(math.min(db, high)),
            column.right,
            y(low),
          ),
          paint..color = color,
        );
      }
      final peak = tap.peakDb.value;
      if (peak.isFinite && peak > _floorDb) {
        canvas.drawRect(
          Rect.fromLTWH(column.left, y(peak), column.width, 1),
          paint..color = palette.display.peakLine,
        );
      }
      if (tap.clip.value) {
        canvas.drawRect(
          Rect.fromLTRB(column.left, 0, column.right, column.top),
          paint..color = palette.clipOn,
        );
      }
    }
  }

  @override
  bool shouldRepaint(_LevelPainter old) =>
      old.lanes != lanes || old.palette != palette;
}
