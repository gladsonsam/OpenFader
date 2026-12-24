// Meter bridge: read-only ladders.
// Unavailable ladders render dark because levels come only from the live engine.
// Freshness comes from the single shell-owned 80 ms loop; this page sends
// nothing to the mixer.

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../core/output_meters.dart';
import '../ui/console.dart';

const bridgeTopDb = 0.0;
const bridgeFloorDb = -72.0;
const _bridgeMarks = [
  bridgeTopDb,
  -12.0,
  -24.0,
  -36.0,
  -48.0,
  -60.0,
  bridgeFloorDb,
];

class BridgeLadder {
  final int ch;
  final String? label;
  final String sub;

  const BridgeLadder({required this.ch, this.label, required this.sub});
}

class BridgeGroup {
  final String key;
  final String title;
  final List<BridgeLadder> ladders;

  const BridgeGroup({
    required this.key,
    required this.title,
    required this.ladders,
  });
}

class BridgeOutputMeter {
  final String target;
  final String label;
  final bool? stereo;
  const BridgeOutputMeter(this.target, this.label, {this.stereo});
}

class BridgeOutputGroup {
  final String title;
  final List<BridgeOutputMeter> meters;
  const BridgeOutputGroup(this.title, this.meters);
}

// NaN means unavailable; negative infinity is a measured silent signal.
class BridgeTap {
  final ValueNotifier<double> db;
  final ValueNotifier<double> peakDb;
  final ValueNotifier<bool> clip;

  BridgeTap({
    double db = double.nan,
    double peakDb = double.nan,
    bool clip = false,
  }) : db = ValueNotifier(db),
       peakDb = ValueNotifier(peakDb),
       clip = ValueNotifier(clip);

  void dispose() {
    db.dispose();
    peakDb.dispose();
    clip.dispose();
  }
}

// Implemented by the shell over the live engine; without groups while offline.
abstract class MetersStore extends ChangeNotifier {
  bool get online;
  bool get demo;
  List<BridgeGroup> get groups;
  BridgeTap tapOf(int ch);
  List<BridgeOutputGroup> get physicalOutputGroups => const [];
  ValueListenable<OutputMeterVm> outputMeterFor(String target);

  Future<void> pollMeters();
}

class U4MetersPage extends StatefulWidget {
  final MetersStore store;
  final VoidCallback? onClose;

  /// Shows a channel on the mixer, or null for one that has no strip there.
  final VoidCallback? Function(int ch)? openChannel;

  const U4MetersPage({
    super.key,
    required this.store,
    this.onClose,
    this.openChannel,
  });

  @override
  State<U4MetersPage> createState() => _U4MetersPageState();
}

class _U4MetersPageState extends State<U4MetersPage> {
  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return Scaffold(
      backgroundColor: palette.page,
      body: SafeArea(
        child: ListenableBuilder(
          listenable: widget.store,
          builder: (context, _) {
            final store = widget.store;
            final banks = [
              for (final group in store.groups)
                if (group.ladders.isNotEmpty)
                  _Bank(group.title, [
                    for (final ladder in group.ladders)
                      _Lanes(
                        1,
                        (width, height) => _strip(ladder, width, height),
                      ),
                  ]),
              for (final group in store.physicalOutputGroups)
                if (group.meters.isNotEmpty)
                  _Bank(group.title, [
                    for (final port in group.meters)
                      _Lanes(
                        // An unknown width keeps room for both sides.
                        port.stereo == false ? 1 : 2,
                        (width, height) => _PhysicalLadder(
                          key: ValueKey(port.target),
                          width: width,
                          height: height,
                          port: port,
                          meter: store.outputMeterFor(port.target),
                        ),
                      ),
                  ]),
            ];
            if (banks.isEmpty) {
              return store.online
                  ? const SizedBox.shrink()
                  : const ConsoleStatus(
                      label: 'No meters while offline',
                      icon: Icons.bar_chart,
                    );
            }
            return Padding(
              padding: const EdgeInsets.all(AppDesign.spaceSm),
              child: LayoutBuilder(
                builder: (context, view) => ConsoleSections(
                  children: [
                    SizedBox(
                      height: view.maxHeight,
                      child: _bridge(
                        context,
                        banks,
                        view,
                        offline: !store.online,
                      ),
                    ),
                  ],
                ),
              ),
            );
          },
        ),
      ),
    );
  }

  Widget _bridge(
    BuildContext context,
    List<_Bank> banks,
    BoxConstraints view, {
    required bool offline,
  }) {
    final room =
        view.maxWidth - 2 * AppDesign.spaceSm - _MeterRow.scaleWidth;
    final columns = _columnsIn(room);
    final rows = _rowsOf(banks, columns);
    final height = _ladderHeight(context, view.maxHeight, rows);
    // A large mixer has more meters than fit on the page.
    return ListView.separated(
      padding: _bridgePadding,
      itemCount: rows.length,
      separatorBuilder: (context, index) =>
          const SizedBox(height: AppDesign.spaceMd),
      itemBuilder: (context, index) => _MeterRow(
        parts: rows[index],
        lane: room / columns,
        height: height,
        note: offline && index == 0 ? 'Offline' : null,
      ),
    );
  }

  Widget _strip(BridgeLadder ladder, double width, double height) => Tooltip(
    excludeFromSemantics: true,
    message: [ladder.sub, ?ladder.label].join(' '),
    child: _opens(
      ladder,
      _Ladder(
        ladder: ladder,
        tap: widget.store.tapOf(ladder.ch),
        width: width,
        height: height,
      ),
    ),
  );

  Widget _opens(BridgeLadder ladder, Widget child) =>
      switch (widget.openChannel?.call(ladder.ch)) {
        final open? => MergeSemantics(
          child: Semantics(
            button: true,
            onTap: open,
            child: ConsoleFocus(
              onTap: open,
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                excludeFromSemantics: true,
                onTap: open,
                child: MouseRegion(
                  cursor: SystemMouseCursors.click,
                  child: child,
                ),
              ),
            ),
          ),
        ),
        null => child,
      };
}

const _bridgePadding = EdgeInsets.symmetric(
  horizontal: AppDesign.spaceSm,
  vertical: AppDesign.spaceMd,
);

/// One meter, or the two sides of a stereo port. They stay together.
class _Lanes {
  final int count;
  final Widget Function(double width, double height) build;
  const _Lanes(this.count, this.build);
}

/// Meters that belong together, under one name.
class _Bank {
  final String title;
  final List<_Lanes> meters;
  const _Bank(this.title, this.meters);

  int get lanes => meters.fold(0, (total, meter) => total + meter.count);
}

/// What one row shows of a bank, from the lane [start] on.
class _Part {
  /// Null where the bank goes on from the row above.
  final String? title;
  final int start;
  final meters = <_Lanes>[];
  _Part(this.title, this.start);

  int get lanes => meters.fold(0, (total, meter) => total + meter.count);
  int get end => start + lanes;
}

/// The least width of a lane, on a phone and on a wider page.
const _narrowLane = 38.0;
const _wideLane = 48.0;

/// Every row of the page has the same lanes, so all the bars stand in line.
/// They come in fours, as the channels of a mixer do.
int _columnsIn(double room) {
  final least = room < AppDesign.narrowBreakpoint ? _narrowLane : _wideLane;
  return math.max(4, (room / least / 4).floor() * 4);
}

/// A bank goes beside the one before it where all of it fits, with an empty
/// lane between them. Else it starts a row, and goes on in the next ones.
List<List<_Part>> _rowsOf(List<_Bank> banks, int columns) {
  final rows = <List<_Part>>[];
  for (final bank in banks) {
    var start = rows.isEmpty ? 0 : rows.last.last.end + 1;
    if (rows.isEmpty || start + bank.lanes > columns) {
      rows.add([]);
      start = 0;
    }
    var part = _Part(bank.title, start);
    rows.last.add(part);
    for (final meter in bank.meters) {
      if (part.end + meter.count > columns) {
        part = _Part(null, 0);
        rows.add([part]);
      }
      part.meters.add(meter);
    }
  }
  return rows;
}

bool _isTitled(List<_Part> row) => row.any((part) => part.title != null);

/// The height at which all the meters fill the page. When that is too short
/// to read, the page scrolls.
double _ladderHeight(
  BuildContext context,
  double page,
  List<List<_Part>> rows,
) {
  final scale = MediaQuery.textScalerOf(context);
  final names = AppDesign.spaceXs + _Ladder.textHeight(scale);
  final around =
      _bridgePadding.vertical +
      // Rounded lines of text need a little more.
      rows.length * (names + 1) +
      rows.where(_isTitled).length * _MeterRow.titleHeight(scale) +
      (rows.length - 1) * AppDesign.spaceMd;
  return ((page - around) / rows.length).clamp(_leastLadder, _mostLadder);
}

const _leastLadder = 132.0;
const _mostLadder = 400.0;

// Adapt provider telemetry to the same visual scale as channel meters.
// Listen directly to the existing meter notifier; this owns no polling timer.
class _PhysicalLadder extends StatefulWidget {
  final BridgeOutputMeter port;
  final ValueListenable<OutputMeterVm> meter;
  final double width;
  final double height;
  const _PhysicalLadder({
    super.key,
    required this.port,
    required this.meter,
    required this.width,
    required this.height,
  });
  @override
  State<_PhysicalLadder> createState() => _PhysicalLadderState();
}

typedef _PortStatus = ({int width, bool available, bool inferred});

class _PhysicalLadderState extends State<_PhysicalLadder> {
  final _taps = [BridgeTap(), BridgeTap()];
  late _PortStatus _status;

  _PortStatus _read() {
    final value = widget.meter.value;
    final width = switch (widget.port.stereo) {
      true => 2,
      false => 1,
      null => value.levels.length == 2 ? 2 : 1,
    };
    final available = value.available && value.levels.length == width;
    for (var i = 0; i < _taps.length; i++) {
      final level = available && i < width ? value.levels[i] : double.nan;
      _taps[i].db.value = !level.isFinite
          ? double.nan
          : level > 0
          // Noise below the scale must not paint the ladder again.
          ? math.max(bridgeFloorDb, 20 * math.log(level) / math.ln10)
          : double.negativeInfinity;
      _taps[i].clip.value = level.isFinite && level >= 1;
    }
    return (
      width: width,
      available: available,
      inferred: available && value.inferred,
    );
  }

  void _update() {
    final next = _read();
    if (next != _status) setState(() => _status = next);
  }

  @override
  void initState() {
    super.initState();
    widget.meter.addListener(_update);
    _status = _read();
  }

  @override
  void didUpdateWidget(covariant _PhysicalLadder oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.meter != widget.meter) {
      oldWidget.meter.removeListener(_update);
      widget.meter.addListener(_update);
    }
    _status = _read();
  }

  @override
  void dispose() {
    widget.meter.removeListener(_update);
    for (final tap in _taps) {
      tap.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Tooltip(
    message: !_status.available
        ? '${widget.port.label} unavailable'
        : _status.inferred
        ? '${widget.port.label} · Socket mapping unverified'
        : widget.port.label,
    child: Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        for (var i = 0; i < _status.width; i++)
          _Ladder(
            ladder: BridgeLadder(
              ch: -1,
              label: widget.port.label,
              sub: [
                if (_status.width == 2) i == 0 ? 'L' : 'R',
                if (!_status.available) '—' else if (_status.inferred) '?',
              ].join(' '),
            ),
            tap: _taps[i],
            width: widget.width,
            height: widget.height,
          ),
      ],
    ),
  );
}

/// One row of the page: the scale, and the meters in their lanes.
class _MeterRow extends StatelessWidget {
  static const scaleWidth = AppDesign.spaceXl;
  final List<_Part> parts;
  final double lane;
  final double height;

  /// At the right end of the names.
  final String? note;
  const _MeterRow({
    required this.parts,
    required this.lane,
    required this.height,
    this.note,
  });

  static double titleHeight(TextScaler scale) =>
      scale.scale(AppDesign.smallLabel) * AppDesign.fullHeight +
      AppDesign.spaceSm;

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    Widget gap(int lanes) => SizedBox(width: lanes * lane);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (_isTitled(parts))
          SizedBox(
            height: titleHeight(MediaQuery.textScalerOf(context)),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                const SizedBox(width: scaleWidth),
                Expanded(
                  child: Stack(
                    children: [
                      for (final (i, part) in parts.indexed)
                        if (part.title case final title?)
                          Positioned(
                            left: part.start * lane + AppDesign.spaceSm,
                            // Up to the next name.
                            width: i + 1 < parts.length
                                ? (parts[i + 1].start - part.start) * lane -
                                      AppDesign.spaceSm
                                : null,
                            right: i + 1 < parts.length ? null : 0,
                            child: Semantics(
                              header: true,
                              child: ConsoleText(
                                title,
                                role: ConsoleTextRole.smallLabel,
                                tone: ConsoleTextTone.muted,
                                weight: FontWeight.w600,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                              ),
                            ),
                          ),
                    ],
                  ),
                ),
                if (note case final note?)
                  ConsoleText(
                    note,
                    role: ConsoleTextRole.smallLabel,
                    tone: ConsoleTextTone.muted,
                  ),
              ],
            ),
          ),
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            SizedBox(
              height: height,
              width: scaleWidth,
              child: ExcludeSemantics(
                child: Stack(
                  clipBehavior: Clip.none,
                  children: [
                    for (final mark in _bridgeMarks)
                      Positioned(
                        top:
                            _LadderPainter.yOf(mark, height) -
                            AppDesign.microText * AppDesign.lineHeight / 2,
                        right: AppDesign.spaceXs,
                        child: Text(
                          mark.toInt().toString(),
                          textScaler: TextScaler.noScaling,
                          style: AppDesign.type(
                            AppDesign.microText,
                            color: palette.mutedText,
                          ),
                        ),
                      ),
                  ],
                ),
              ),
            ),
            for (final (i, part) in parts.indexed) ...[
              if (i > 0) gap(part.start - parts[i - 1].end),
              for (final meter in part.meters)
                SizedBox(
                  width: meter.count * lane,
                  child: meter.build(lane, height),
                ),
            ],
          ],
        ),
      ],
    );
  }
}

class _Ladder extends StatelessWidget {
  final BridgeLadder ladder;
  final BridgeTap tap;
  final double height;
  final double width;

  const _Ladder({
    required this.ladder,
    required this.tap,
    required this.width,
    required this.height,
  });

  /// Two lines for every name, so that the numbers stay on one line.
  static double nameHeight(TextScaler scale) =>
      scale.scale(AppDesign.caption) * 2.2;

  /// Of the name and the number.
  static double textHeight(TextScaler scale) =>
      nameHeight(scale) +
      scale.scale(AppDesign.minorText) * AppDesign.fullHeight;

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    // A factory name such as "Bus 3" puts its number on the second line.
    final numbered = ladder.sub.isEmpty
        ? RegExp(r'^(.+) (\S+)$').firstMatch(ladder.label ?? '')
        : null;
    final name = numbered?[1] ?? ladder.label ?? '-';
    final number = numbered?[2] ?? ladder.sub;
    // The level moves too fast to be told, but not that it was too high.
    return ValueListenableBuilder(
      valueListenable: tap.clip,
      builder: (context, clip, child) => Semantics(
        container: true,
        label: [
          ladder.label ?? '',
          ladder.sub,
        ].where((part) => part.isNotEmpty).join(', ')
            .replaceAll('—', 'unavailable')
            .replaceAll('?', 'unverified'),
        value: clip ? 'Clipped' : null,
        excludeSemantics: true,
        child: child,
      ),
      child: SizedBox(
      width: width,
      child: Column(
        children: [
          RepaintBoundary(
            child: CustomPaint(
              size: Size(width, height),
              painter: _LadderPainter(
                tap: tap,
                palette: ConsolePalette.of(context),
              ),
            ),
          ),
          const SizedBox(height: AppDesign.spaceXs),
          Container(
            height: nameHeight(MediaQuery.textScalerOf(context)),
            alignment: Alignment.bottomCenter,
            padding: const EdgeInsets.symmetric(
              horizontal: AppDesign.spaceXs / 2,
            ),
            child: ConsoleFitText(
              [name],
              wrap: true,
              style: AppDesign.text(
                family: AppDesign.font,
                size: width < 49 ? AppDesign.minorText : AppDesign.caption,
                color: palette.text,
              ),
            ),
          ),
          ConsoleShrink(child: Text(
            number.isEmpty ? " " : number,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            textAlign: TextAlign.center,
            style: AppDesign.text(
              family: AppDesign.font,
              size: AppDesign.minorText,
              color: palette.mutedText,
            ),
          )),
        ],
      ),
      ),
    );
  }
}

class _LadderPainter extends CustomPainter {
  final BridgeTap tap;
  final ConsolePalette palette;
  static const _top = 9.0;
  _LadderPainter({required this.tap, required this.palette})
    : super(repaint: Listenable.merge([tap.db, tap.peakDb, tap.clip]));

  static double yOf(double db, double height) =>
      _top +
      ((bridgeTopDb - db) / (bridgeTopDb - bridgeFloorDb)) * (height - _top);

  @override
  void paint(Canvas canvas, Size size) {
    final colW = (size.width * .42).clamp(16.0, 28.0).roundToDouble();
    final colL = ((size.width - colW) / 2).roundToDouble();
    const clipS = 6.0;
    const colTop = _top;
    final h = size.height - colTop;
    if (h <= 0) return;

    final db = tap.db.value;
    final hasData = db.isFinite;
    final lv = hasData ? db.clamp(bridgeFloorDb, bridgeTopDb) : bridgeFloorDb;

    // They run on through the lanes beside this one.
    for (final mark in _bridgeMarks) {
      canvas.drawRect(
        Rect.fromLTWH(0, yOf(mark, size.height) - .5, size.width, 1),
        Paint()..color = palette.line,
      );
    }

    canvas.drawRect(
      Rect.fromLTWH(colL, colTop, colW, h),
      Paint()..color = palette.groove(palette.chip),
    );

    if (db.isNaN) {
      canvas.drawLine(
        Offset(colL, colTop + h / 2),
        Offset(colL + colW, colTop + h / 2),
        Paint()
          ..color = palette.display.scaleTick
          ..strokeWidth = 2,
      );
    }

    if (hasData && lv > bridgeFloorDb) {
      final fillY = yOf(lv, size.height);
      for (final band in [
        (lo: bridgeFloorDb, hi: -12.0, c: palette.meterGreen),
        (lo: -12.0, hi: -6.0, c: palette.meterAmber),
        (lo: -6.0, hi: bridgeTopDb, c: palette.meterRed),
      ]) {
        final yHi = yOf(band.hi, size.height);
        final yLo = yOf(band.lo, size.height);
        final top = fillY > yHi ? fillY : yHi;
        if (top < yLo) {
          canvas.drawRect(
            Rect.fromLTWH(colL, top, colW, yLo - top),
            Paint()..color = band.c,
          );
        }
      }
    }

    final peak = tap.peakDb.value;
    if (hasData && peak.isFinite && peak > bridgeFloorDb) {
      final py = yOf(
        peak.clamp(bridgeFloorDb, bridgeTopDb),
        size.height,
      ).clamp(colTop, colTop + h - 2);
      canvas.drawRect(
        Rect.fromLTWH(colL, py, colW, 2),
        Paint()..color = palette.display.peakLine,
      );
    }

    canvas.drawRect(
      Rect.fromLTWH(colL, 0, colW, clipS),
      Paint()..color = tap.clip.value ? palette.clipOn : palette.clipOff,
    );
  }

  @override
  bool shouldRepaint(_LadderPainter old) =>
      old.tap != tap || old.palette != palette;
}
