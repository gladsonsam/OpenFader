// Meter bridge: read-only ladders and provider-owned monitor controls.
// Unavailable ladders render dark because levels come only from the live engine.
// Freshness comes from the single shell-owned 80 ms loop; this page sends
// spectrum_target for the visible strip while visible and clears it on dispose.
import '../widgets/inline_feedback.dart';

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../core/output_meters.dart';
import '../ui/console.dart';
import '../core/destination_controls.dart';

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
  final String? collapsedReason;

  const BridgeGroup({
    required this.key,
    required this.title,
    required this.ladders,
    this.collapsedReason,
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

// Implemented by the shell over the live engine; offline groups collapse.
abstract class MetersStore extends ChangeNotifier {
  bool get online;
  bool get demo;
  int get controlAccessEpoch;
  int get connectionEpoch;
  List<BridgeGroup> get groups;
  BridgeTap tapOf(int ch);
  List<BridgeOutputGroup> get physicalOutputGroups => const [];
  List<DestinationControlVm> get monitorControls => const [];
  bool monitorControlIsCurrent(DestinationControlVm control) => false;
  Future<String?> setMonitorControl(
    DestinationControlVm control,
    double value,
  ) async => 'Monitor control unavailable.';
  ValueListenable<OutputMeterVm> outputMeterFor(String target);

  Future<void> pollMeters();

  void setSpectrumTarget(int? ch);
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
  final _feedback = InlineFeedbackController();
  int? _target;

  Future<void> _editMonitor(
    BuildContext anchor,
    DestinationControlVm row,
  ) async {
    // The menu and its result belong to the revision the user opened.
    // A rebuild must never substitute the newest row in a pending callback.
    final store = widget.store;
    final session = store.connectionEpoch;
    final access = store.controlAccessEpoch;
    bool current() =>
        mounted &&
        identical(widget.store, store) &&
        store.connectionEpoch == session &&
        store.controlAccessEpoch == access &&
        store.monitorControlIsCurrent(row);
    if (row.value == null || !current()) return;
    final settled = InlineFeedbackScope.clearOnSuccess(anchor);
    final selected = row.numeric
        ? await showConsoleDialog<double>(
            anchor,
            builder: (_) =>
                _MonitorPosition(store: store, row: row, current: current),
          )
        : await showAnchoredMenu<double>(anchor, [
            for (final choice in row.choices)
              CheckedPopupMenuItem<double>(
                value: choice.value,
                checked: choice.value == row.value,
                child: Text(choice.label),
              ),
          ]);
    if (!mounted ||
        !anchor.mounted ||
        selected == null ||
        selected == row.value) {
      return;
    }
    if (!current() || !row.allowsValue(selected)) {
      _feedback.show('Monitor settings changed.');
      return;
    }
    final error = await store.setMonitorControl(row, selected);
    if (!mounted) return;
    if (error == null) {
      settled();
    } else {
      _feedback.show(error);
    }
  }

  @override
  void didUpdateWidget(covariant U4MetersPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.store != widget.store) {
      oldWidget.store.removeListener(_retarget);
      oldWidget.store.setSpectrumTarget(null);
      _target = null;
      widget.store.addListener(_retarget);
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _retarget();
      });
    }
  }

  @override
  void initState() {
    super.initState();
    widget.store.addListener(_retarget);
    WidgetsBinding.instance.addPostFrameCallback((_) => _retarget());
  }

  /// Analyser follows the first visible ladder.
  void _retarget() {
    final first = widget.store.groups
        .where((g) => g.ladders.isNotEmpty)
        .firstOrNull
        ?.ladders
        .first
        .ch;
    if (first != _target) {
      _target = first;
      widget.store.setSpectrumTarget(first);
    }
  }

  @override
  void dispose() {
    widget.store.removeListener(_retarget);
    widget.store.setSpectrumTarget(null);
    _feedback.dispose();
    super.dispose();
  }

  void _openMonitor() {
    final store = widget.store;
    showConsoleDialog<void>(
      context,
      builder: (context) => Dialog(
        backgroundColor: ConsolePalette.of(context).panel,
        insetPadding: AppDesign.pagePadding,
        shape: const RoundedRectangleBorder(borderRadius: AppDesign.radius),
        child: SizedBox(
          width: 396,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 6, 6, 4),
                child: Row(
                  children: [
                    const Icon(Icons.headphones, size: 20),
                    const SizedBox(width: AppDesign.spaceSm),
                    Expanded(
                      child: Text(
                        'Monitor',
                        style: AppDesign.type(
                          AppDesign.sectionTitle,
                          weight: FontWeight.w600,
                        ),
                      ),
                    ),
                    ConsoleIconButton(
                      label: 'Close',
                      onPressed: () => Navigator.pop(context),
                      child: const Icon(Icons.close),
                    ),
                  ],
                ),
              ),
              Flexible(
                child: SingleChildScrollView(
                  padding: const EdgeInsets.only(bottom: AppDesign.spaceSm),
                  child: InlineFeedbackScope(
                    controller: _feedback,
                    builder: (context) => ListenableBuilder(
                      listenable: store,
                      builder: (context, _) =>
                          _MonitorControls(store: store, onEdit: _editMonitor),
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return InlineFeedbackScope(
      expand: true,
      controller: _feedback,
      builder: (context) => Scaffold(
        backgroundColor: palette.page,
        body: SafeArea(
          child: ListenableBuilder(
            listenable: widget.store,
            builder: (context, _) {
              final store = widget.store;
              final groups = store.groups;
              final monitor = store.monitorControls.isEmpty
                  ? null
                  : ConsoleButton(
                      variant: ConsoleButtonVariant.quiet,
                      icon: Icons.headphones,
                      label: 'Monitor',
                      onPressed: _openMonitor,
                    );
              return LayoutBuilder(
                builder: (context, view) {
                  final outputs = _packPorts(
                    store.physicalOutputGroups,
                    view.maxWidth - 2 * AppDesign.spaceMd,
                  );
                  final height = _ladderHeight(context, view, groups, outputs);
                  return SingleChildScrollView(
                    padding: const EdgeInsets.all(AppDesign.spaceMd),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      spacing: AppDesign.spaceMd,
                      children: [
                        if (monitor != null &&
                            (groups.isEmpty || groups.first.ladders.isEmpty))
                          Align(
                            alignment: Alignment.centerRight,
                            child: monitor,
                          ),
                        for (final group in groups)
                          if (group.ladders.isNotEmpty)
                            _LadderGroup(
                              group: group,
                              action: identical(group, groups.first)
                                  ? monitor
                                  : null,
                              online: store.online,
                              tapOf: store.tapOf,
                              openChannel: widget.openChannel,
                              height: height,
                            )
                          else
                            _CollapsedGroup(group: group),
                        if (groups.isEmpty && !store.online)
                          const Text('Offline · No meter data'),
                        if (outputs.isNotEmpty)
                          _PortBanks(
                            store: store,
                            rows: outputs,
                            height: height,
                          ),
                      ],
                    ),
                  );
                },
              );
            },
          ),
        ),
      ),
    );
  }
}

typedef _PortRow = List<({int width, BridgeOutputGroup group})>;

// Pack consecutive short banks into the same row when they both fit.
// Count lanes, not ports. Unknown stereo widths keep room for both sides.
List<_PortRow> _packPorts(List<BridgeOutputGroup> groups, double available) {
  const gap = AppDesign.spaceMd;
  const gutter = 2 * AppDesign.spaceMd + _MeterRow.scaleWidth;
  final rows = <_PortRow>[];
  var used = 0.0;
  for (final group in groups) {
    if (group.meters.isEmpty) continue;
    final lanes = group.meters.fold<int>(
      0,
      (total, meter) => total + (meter.stereo == false ? 1 : 2),
    );
    final width = math.max(162, (gutter + lanes * _MeterRow.minWidth).ceil());
    if (rows.isEmpty || used + width > available) {
      rows.add([]);
      used = 0;
    }
    rows.last.add((width: width, group: group));
    used += width + gap;
  }
  return rows;
}

/// The height at which all the meters fill the page. When that is too short
/// to read, the page scrolls.
double _ladderHeight(
  BuildContext context,
  BoxConstraints view,
  List<BridgeGroup> groups,
  List<_PortRow> outputs,
) {
  final scale = MediaQuery.textScalerOf(context);
  final width =
      view.maxWidth -
      2 * AppDesign.spaceMd -
      AppDesign.panelPadding.horizontal -
      _MeterRow.scaleWidth;
  final cards = [
    for (final group in groups)
      if (group.ladders.isNotEmpty)
        _MeterRow.rowsOf(group.ladders.length, width),
    for (final _ in outputs) 1,
  ];
  if (cards.isEmpty) return _leastLadder;
  final rows = cards.reduce((a, b) => a + b);
  final names =
      AppDesign.spaceMd +
      scale.scale(AppDesign.caption + AppDesign.minorText) * 1.3;
  final around =
      AppDesign.spaceMd * (cards.length + 1) +
      cards.length *
          (AppDesign.panelPadding.vertical +
              scale.scale(AppDesign.smallLabel) * 1.3 +
              AppDesign.spaceSm) +
      // The button beside the first title.
      AppDesign.touchTarget -
      scale.scale(AppDesign.smallLabel) +
      rows * names +
      (rows - cards.length) * AppDesign.spaceSm;
  return ((view.maxHeight - around) / rows).clamp(_leastLadder, _mostLadder);
}

const _leastLadder = 84.0;
const _mostLadder = 340.0;

class _PortBanks extends StatelessWidget {
  final MetersStore store;
  final List<_PortRow> rows;
  final double height;
  const _PortBanks({
    required this.store,
    required this.rows,
    required this.height,
  });

  @override
  Widget build(BuildContext context) {
    const gap = AppDesign.spaceMd;
    return Column(
      spacing: gap,
      children: [
        for (final row in rows)
          Row(
            spacing: gap,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              for (final bank in row)
                Expanded(
                  flex: bank.width,
                  child: _PhysicalOutputs(
                    group: bank.group,
                    meterOf: store.outputMeterFor,
                    height: height,
                  ),
                ),
            ],
          ),
      ],
    );
  }
}

class _PhysicalOutputs extends StatelessWidget {
  final BridgeOutputGroup group;
  final ValueListenable<OutputMeterVm> Function(String) meterOf;
  final double height;
  const _PhysicalOutputs({
    required this.group,
    required this.meterOf,
    required this.height,
  });

  @override
  Widget build(BuildContext context) {
    final lanes = group.meters.fold<int>(
      0,
      (total, meter) => total + (meter.stereo == false ? 1 : 2),
    );
    return _MeterRow(
      title: group.title,
      lanes: lanes,
      height: height,
      buildLadders: (width, height) => [
        for (final meter in group.meters)
          _PhysicalLadder(
            key: ValueKey(meter.target),
            width: width,
            height: height,
            port: meter,
            meter: meterOf(meter.target),
          ),
      ],
    );
  }
}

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

class _LadderGroup extends StatelessWidget {
  final BridgeGroup group;
  final bool online;
  final Widget? action;
  final BridgeTap Function(int ch) tapOf;
  final VoidCallback? Function(int ch)? openChannel;
  final double height;

  const _LadderGroup({
    required this.height,
    required this.group,
    required this.online,
    required this.tapOf,
    this.openChannel,
    this.action,
  });

  @override
  Widget build(BuildContext context) => _MeterRow(
    title: online ? group.title : '${group.title} · Offline',
    action: action,
    lanes: group.ladders.length,
    height: height,
    stacks: true,
    buildLadders: (width, height) => [
      for (final ladder in group.ladders)
        Tooltip(
          message: [
            ladder.sub,
            if (ladder.label != null) ladder.label,
          ].join(' '),
          child: _opens(
            ladder,
            _Ladder(
              ladder: ladder,
              tap: tapOf(ladder.ch),
              width: width,
              height: height,
            ),
          ),
        ),
    ],
  );

  Widget _opens(BridgeLadder ladder, Widget child) =>
      switch (openChannel?.call(ladder.ch)) {
        final open? => Semantics(
          button: true,
          onTap: open,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            excludeFromSemantics: true,
            onTap: open,
            child: MouseRegion(cursor: SystemMouseCursors.click, child: child),
          ),
        ),
        null => child,
      };
}

class _MeterRow extends StatelessWidget {
  // The scale stays in view while the bank scrolls. Use the same spacing for
  // input, output and stereo lanes so the ticks read across the whole bank.
  static const scaleWidth = 24.0;
  static const minWidth = 40.0;
  final String title;
  final Widget? action;
  final int lanes;
  final double height;
  final List<Widget> Function(double width, double height) buildLadders;

  /// Puts what does not fit in one row below it. One lane for each ladder.
  final bool stacks;
  const _MeterRow({
    required this.title,
    required this.lanes,
    required this.height,
    required this.buildLadders,
    this.stacks = false,
    this.action,
  });

  static int rowsOf(int lanes, double width) =>
      (lanes / math.max(1, (width / minWidth).floor())).ceil();

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final scale = SizedBox(
      height: height,
      width: scaleWidth,
      child: ExcludeSemantics(
        child: Stack(
          clipBehavior: Clip.none,
          children: [
            for (final mark in _bridgeMarks)
              Positioned(
                top: _LadderPainter.yOf(mark, height) - 6,
                right: 4,
                child: Text(
                  mark.toInt().toString(),
                  textScaler: TextScaler.noScaling,
                  style: AppDesign.type(
                    AppDesign.tickLabel,
                    color: palette.mutedText,
                  ),
                ),
              ),
          ],
        ),
      ),
    );
    return ConsolePanel(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Expanded(
                child: Text(
                  title,
                  style: AppDesign.type(
                    AppDesign.smallLabel,
                    color: palette.text,
                    weight: FontWeight.w600,
                  ),
                ),
              ),
              ?action,
            ],
          ),
          const SizedBox(height: AppDesign.spaceSm),
          LayoutBuilder(
            builder: (context, constraints) {
              final room = constraints.maxWidth - scaleWidth;
              final rows = stacks ? rowsOf(lanes, room) : 1;
              final across = (lanes / rows).ceil();
              final visible = (room / minWidth).floor().clamp(1, across);
              final ladders = buildLadders(
                (room / visible).clamp(minWidth, 76.0),
                height,
              );
              return Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                spacing: AppDesign.spaceSm,
                children: [
                  for (var row = 0; row < rows; row++)
                    Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        scale,
                        Expanded(
                          child: SingleChildScrollView(
                            scrollDirection: Axis.horizontal,
                            child: Row(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: rows == 1
                                  ? ladders
                                  : ladders
                                        .skip(row * across)
                                        .take(across)
                                        .toList(),
                            ),
                          ),
                        ),
                      ],
                    ),
                ],
              );
            },
          ),
        ],
      ),
    );
  }
}

class _CollapsedGroup extends StatelessWidget {
  final BridgeGroup group;
  const _CollapsedGroup({required this.group});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final reason = group.collapsedReason == 'offline'
        ? 'no data (offline)'
        : (group.collapsedReason ?? '');
    return Opacity(
      opacity: 0.75,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 7),
        decoration: BoxDecoration(
          color: palette.panel,
          border: Border.all(color: palette.selected),
          borderRadius: const BorderRadius.all(Radius.circular(10)),
        ),
        child: Row(
          children: [
            Text(
              group.title,
              style: AppDesign.text(
                family: AppDesign.font,
                size: AppDesign.caption,
                weight: FontWeight.w600,
                color: palette.mutedText,
              ),
            ),
            const SizedBox(width: 10),
            Expanded(
              child: Text(
                reason,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: AppDesign.text(
                  family: AppDesign.font,
                  size: AppDesign.minorText,
                  color: palette.textSubtle,
                ),
              ),
            ),
          ],
        ),
      ),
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

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    // A factory name such as "Bus 3" puts its number on the second line.
    final numbered = ladder.sub.isEmpty
        ? RegExp(r'^(.+) (\S+)$').firstMatch(ladder.label ?? '')
        : null;
    final name = numbered?[1] ?? ladder.label ?? '-';
    final number = numbered?[2] ?? ladder.sub;
    return SizedBox(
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
          const SizedBox(height: AppDesign.spaceMd),
          Text(
            name,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            textAlign: TextAlign.center,
            style: AppDesign.text(
              family: AppDesign.font,
              size: width < 49 ? AppDesign.minorText : AppDesign.caption,
              color: palette.text,
            ),
          ),
          Text(
            number.isEmpty ? " " : number,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            textAlign: TextAlign.center,
            style: AppDesign.text(
              family: AppDesign.font,
              size: AppDesign.minorText,
              color: palette.mutedText,
            ),
          ),
        ],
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
    const colW = 12.0;
    final colL = (size.width - colW) / 2;
    const clipS = 6.0;
    const colTop = _top;
    final h = size.height - colTop;
    if (h <= 0) return;

    final db = tap.db.value;
    final hasData = db.isFinite;
    final lv = hasData ? db.clamp(bridgeFloorDb, bridgeTopDb) : bridgeFloorDb;

    canvas.drawRect(
      Rect.fromLTWH(colL, colTop, colW, h),
      Paint()..color = palette.groove(palette.well),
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

    for (final mark in _bridgeMarks) {
      final y = yOf(mark, size.height);
      canvas.drawRect(
        Rect.fromLTWH(colL - 4, y - 0.5, 4, 1),
        Paint()..color = palette.scaleTick,
      );
      canvas.drawRect(
        Rect.fromLTWH(colL + colW, y - 0.5, 4, 1),
        Paint()..color = palette.scaleTick,
      );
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
      Rect.fromLTWH(colL + 1, 0, clipS, clipS),
      Paint()..color = tap.clip.value ? palette.clipOn : palette.clipOff,
    );
  }

  @override
  bool shouldRepaint(_LadderPainter old) =>
      old.tap != tap || old.palette != palette;
}

class _MonitorControls extends StatelessWidget {
  final MetersStore store;
  final void Function(BuildContext, DestinationControlVm) onEdit;
  const _MonitorControls({required this.store, required this.onEdit});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final rows = store.monitorControls;
    if (rows.isEmpty) return const Text('Monitor unavailable');
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        for (final row in rows) ...[
          Divider(height: 1, indent: 16, endIndent: 16, color: palette.divider),
          _setting(context, row),
        ],
      ],
    );
  }

  Widget _setting(BuildContext context, DestinationControlVm row) {
    final palette = ConsolePalette.of(context);
    final enabled = row.available && store.monitorControlIsCurrent(row);
    final pending = row.authority == 'accepted';
    final content = Container(
      constraints: const BoxConstraints(minHeight: AppDesign.controlHeight),
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 6),
      child: Row(
        children: [
          Expanded(
            child: Text(
              row.label,
              style: AppDesign.type(AppDesign.body, color: palette.text),
            ),
          ),
          const SizedBox(width: AppDesign.spaceSm),
          Flexible(
            fit: FlexFit.tight,
            child: Text(
              row.valueLabel ?? 'Unavailable',
              textAlign: TextAlign.end,
              style: AppDesign.type(
                AppDesign.body,
                weight: FontWeight.w600,
                color: enabled ? palette.accent : palette.mutedText,
              ),
            ),
          ),
          const SizedBox(width: AppDesign.spaceXs),
          if (pending)
            const Tooltip(
              message: 'Unconfirmed',
              child: Icon(Icons.schedule, size: 18),
            )
          else
            Icon(
              row.numeric ? Icons.chevron_right : Icons.expand_more,
              size: 18,
              color: enabled ? palette.mutedText : palette.mutedText,
            ),
        ],
      ),
    );
    return Semantics(
      button: true,
      enabled: enabled,
      child: Tooltip(
        message: row.description,
        child: Builder(
          builder: (anchor) => InkWell(
            onTap: enabled ? () => onEdit(anchor, row) : null,
            child: content,
          ),
        ),
      ),
    );
  }
}

class _MonitorPosition extends StatefulWidget {
  final MetersStore store;
  final DestinationControlVm row;
  final bool Function() current;
  const _MonitorPosition({
    required this.store,
    required this.row,
    required this.current,
  });

  @override
  State<_MonitorPosition> createState() => _MonitorPositionState();
}

class _MonitorPositionState extends State<_MonitorPosition> {
  late double _value = widget.row.value!;

  @override
  Widget build(BuildContext context) {
    final row = widget.row;
    final positions = row.positions;
    final discrete = positions.isNotEmpty;
    final index = positions.indexWhere((stop) => stop.value == _value);
    final min = discrete ? 0.0 : row.min!;
    final max = discrete ? (positions.length - 1).toDouble() : row.max!;
    final position = discrete ? index.toDouble() : _value;
    final step = discrete ? 1.0 : row.step;
    String label(double value) => discrete
        ? positions[value.round()].label
        : '${value.toStringAsFixed(row.decimals)} ${row.unit}'.trim();
    void change(double next) {
      final value = discrete
          ? positions[next.round()].value
          : row.wireValue(next);
      if (value != null && value != _value) setState(() => _value = value);
    }

    return ConsoleDialog(
      title: row.label,
      scrollable: false,
      content: SizedBox(
        width: 340,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Row(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                if (step != null)
                  ConsoleIconButton(
                    label: 'Decrease ${row.label}',
                    onPressed: position > min
                        ? () => change((position - step).clamp(min, max))
                        : null,
                    child: const Icon(Icons.remove),
                  ),
                Expanded(
                  child: Text(
                    label(position),
                    textAlign: TextAlign.center,
                    style: consoleTextStyle(
                      context,
                      ConsoleTextRole.sheetTitle,
                    ).copyWith(fontWeight: FontWeight.w600),
                  ),
                ),
                if (step != null)
                  ConsoleIconButton(
                    label: 'Increase ${row.label}',
                    onPressed: position < max
                        ? () => change((position + step).clamp(min, max))
                        : null,
                    child: const Icon(Icons.add),
                  ),
              ],
            ),
            Slider(
              min: min,
              max: max,
              divisions: discrete ? positions.length - 1 : null,
              value: position.clamp(min, max),
              semanticFormatterCallback: label,
              onChanged: change,
            ),
          ],
        ),
      ),
      actions: [
        ConsoleButton(
          variant: ConsoleButtonVariant.quiet,
          size: ConsoleButtonSize.regular,
          onPressed: () => Navigator.pop(context),
          label: 'Cancel',
        ),
        ListenableBuilder(
          listenable: widget.store,
          builder: (context, _) {
            final current = widget.current();
            return ConsoleButton(
              variant: ConsoleButtonVariant.primary,
              size: ConsoleButtonSize.regular,
              onPressed: current && _value != row.value
                  ? () => Navigator.pop(context, _value)
                  : null,
              label: current ? 'Apply' : 'Changed',
            );
          },
        ),
      ],
    );
  }
}
