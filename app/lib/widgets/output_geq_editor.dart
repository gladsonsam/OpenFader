import 'inline_feedback.dart';

import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../core/destination_controls.dart';
import '../core/control_reset.dart';
import '../core/output_geq.dart';
import '../core/output_presets.dart';
import '../core/output_processing.dart';
import '../core/plain_key.dart';
import '../ui/console.dart';
import 'channel/graph_touch_surface.dart';

/// Flat and freehand edits share the same local draft. Only Apply writes.
class OutputGeqDraftActions extends StatelessWidget {
  final OutputProcessingStore store;
  const OutputGeqDraftActions({super.key, required this.store});

  void _open(BuildContext context) {
    final target = store.captureOutputGeqDraftTarget();
    if (target == null) {
      InlineFeedbackScope.show(context, 'Graphic EQ unavailable');
      return;
    }
    showConsoleDialog<void>(
      context,
      barrierDismissible: false,
      builder: (_) => _OutputGeqEditor(store: store, target: target),
    );
  }

  @override
  Widget build(BuildContext context) =>
      InlineFeedbackScope(expand: false, builder: _build);

  Widget _build(BuildContext context) => ConsoleKey(
        expand: true,
        onPressed: () => _open(context),
        icon: Icons.gesture,
        label: 'Draw',
      );
}

class _OutputGeqEditor extends StatefulWidget {
  final OutputProcessingStore store;
  final OutputPresetTarget target;
  const _OutputGeqEditor({required this.store, required this.target});
  @override
  State<_OutputGeqEditor> createState() => _OutputGeqEditorState();
}

class _OutputGeqEditorState extends State<_OutputGeqEditor> {
  late final List<DestinationControlVm> _bands;
  late final List<double> _gains;
  late final double _min;
  late final double _max;
  int _selected = 0;
  Offset? _previous;

  /// The finger that draws, and the curve before it came down.
  int? _pointer;
  List<double> _before = const [];
  bool _applying = false;
  bool _finished = false;
  bool _stopping = false;
  String? _invalid;
  String? _message;
  bool get _editable => !_applying && !_finished && _invalid == null;
  bool get _canFlat =>
      _gains.any((v) => v != 0) && _bands.every((c) => c.allowsValue(0));
  bool get _changed => _bands.indexed.any((e) => e.$2.value != _gains[e.$1]);

  @override
  void initState() {
    super.initState();
    _bands = outputGeqBands(widget.target.controls);
    _gains = [for (final band in _bands) band.value!];
    _min = _bands.map((c) => c.min!).reduce(math.min);
    _max = _bands.map((c) => c.max!).reduce(math.max);
    widget.store.addListener(_observe);
  }

  void _observe() {
    if (!_editable) return;
    final error = widget.store.outputGeqDraftTargetError(widget.target);
    // Staleness is permanent for this draft, even if the peer restores a value.
    if (error != null && mounted) setState(() => _invalid = error);
  }

  @override
  void dispose() {
    widget.store.removeListener(_observe);
    if (_applying) widget.store.cancelOutputPresetRecall();
    super.dispose();
  }

  void _setSelectedGain(double value) => setState(
      () => _gains[_selected] = outputGeqDraftGain(_bands[_selected], value));

  String _gainText(double value) {
    final band = _bands[_selected];
    return '${value.toStringAsFixed(band.decimals)} ${band.unit}';
  }

  Future<void> _choose(BuildContext anchor) async {
    final index = await showAnchoredMenu<int>(anchor, [
      for (final (index, band) in _bands.indexed)
        CheckedPopupMenuItem(
          checked: index == _selected,
          value: index,
          child: Text(band.label),
        ),
    ]);
    if (index != null && mounted) setState(() => _selected = index);
  }

  void _draw(Offset point, Size size) {
    if (!_editable || size.width <= 0 || size.height <= 0) return;
    final current = Offset(
      point.dx.clamp(0, size.width),
      point.dy.clamp(0, size.height),
    );
    final previous = _previous ?? current;
    int index(double x) =>
        (x / size.width * _bands.length).floor().clamp(0, _bands.length - 1);
    final first = index(previous.dx);
    final last = index(current.dx);
    setState(() {
      for (var i = math.min(first, last); i <= math.max(first, last); i++) {
        final center = size.width * (i + .5) / _bands.length;
        final t = first == last || current.dx == previous.dx
            ? 1.0
            : ((center - previous.dx) / (current.dx - previous.dx)).clamp(
                0.0,
                1.0,
              );
        final y = previous.dy + (current.dy - previous.dy) * t;
        _gains[i] = outputGeqDraftGain(
          _bands[i],
          _max - y / size.height * (_max - _min),
        );
      }
      _selected = last;
      _previous = current;
    });
  }

  void _drawDown(PointerDownEvent event, Size size) {
    if (!_editable || _pointer != null) return;
    _pointer = event.pointer;
    _before = List.of(_gains);
    _previous = null;
    _draw(event.localPosition, size);
  }

  void _drawEnd(PointerEvent event) {
    if (event.pointer != _pointer) return;
    _pointer = null;
    _previous = null;
    if (event is PointerCancelEvent && _editable) {
      setState(() => _gains.setAll(0, _before));
    }
  }

  Future<void> _apply() async {
    if (!_editable || !_changed) return;
    final error = widget.store.outputGeqDraftTargetError(widget.target);
    if (error != null) {
      setState(() => _invalid = error);
      return;
    }
    setState(() => _applying = true);
    final result = await widget.store.applyOutputGeqDraft(widget.target, {
      for (var i = 0; i < _bands.length; i++) _bands[i].id: _gains[i],
    });
    if (!mounted) return;
    setState(() {
      _applying = false;
      _finished = true;
      _message =
          result.error ??
          '${result.confirmed} of ${result.total} bands verified.';
    });
  }

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final band = _bands[_selected];
    final members = _bands.expand((b) => b.members).toSet();
    final linked = members.length > 1;
    final scope = linked
        ? members
              .map((key) => widget.store.outputTargets[key] ?? plainKey(key))
              .join(' + ')
        : widget.target.name;
    return PopScope(
      canPop: !_applying,
      child: ConsoleDialog(
        scrollable: false,
        maxWidth: 760,
        title: '$scope, Graphic EQ draft',
        content: SizedBox(
          width: 760,
          child: SingleChildScrollView(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                SizedBox(
                  height: 220,
                  child: LayoutBuilder(
                    builder: (context, constraints) {
                      final size = Size(
                        constraints.maxWidth,
                        constraints.maxHeight,
                      );
                      return Semantics(
                        container: true,
                        label: 'Graphic EQ curve',
                        hint: 'Draw a curve, or set each band with Band and Gain below.',
                        child: U4GraphTouchSurface(
                          onDown: (event) => _drawDown(event, size),
                          onMove: (event) {
                            if (event.pointer == _pointer) {
                              _draw(event.localPosition, size);
                            }
                          },
                          onUp: _drawEnd,
                          onCancel: _drawEnd,
                          child: CustomPaint(
                            painter: _GeqDraftPainter(
                              List.of(_gains),
                              _bands,
                              _min,
                              _max,
                              _selected,
                              palette.display,
                            ),
                            child: Padding(
                              padding: const EdgeInsets.all(AppDesign.spaceXs),
                              child: Column(
                                mainAxisAlignment:
                                    MainAxisAlignment.spaceBetween,
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  for (final end in [_max, _min])
                                    ConsoleText(
                                      '${end > 0 ? '+' : ''}${end.toStringAsFixed(0)} dB',
                                      role: ConsoleTextRole.smallLabel,
                                      tone: ConsoleTextTone.muted,
                                    ),
                                ],
                              ),
                            ),
                          ),
                        ),
                      );
                    },
                  ),
                ),
                Row(
                  mainAxisAlignment: MainAxisAlignment.spaceBetween,
                  children: [
                    for (final end in [_bands.first, _bands.last])
                      ConsoleText(
                        end.label,
                        role: ConsoleTextRole.smallLabel,
                        tone: ConsoleTextTone.muted,
                      ),
                  ],
                ),
                const SizedBox(height: AppDesign.spaceMd),
                Builder(
                  builder: (anchor) => ConsoleChoiceRow(
                    label: 'Band',
                    value: band.label,
                    onTap: _editable ? () => _choose(anchor) : null,
                  ),
                ),
                const SizedBox(height: AppDesign.spaceSm),
                ConsoleSlider(
                  headed: true,
                  label: 'Gain',
                  semanticLabel: '${band.label}, gain',
                  text: _gainText(_gains[_selected]),
                  format: _gainText,
                  value: _gains[_selected].clamp(band.min!, band.max!),
                  min: band.min!,
                  max: band.max!,
                  resetEnabled:
                      numericResetValue(band.min!, band.max!) != null,
                  resetValue: 0,
                  enabled: _editable,
                  onChanged: _setSelectedGain,
                ),
                ConsoleBusyBar(busy: _applying),
                ConsoleStatusLine(
                  _invalid ?? _message,
                  tone: ConsoleTextTone.normal,
                ),
              ],
            ),
          ),
        ),
        actions: [
          ConsoleButton(
            size: ConsoleButtonSize.regular,
            onPressed: _editable && _canFlat
                ? () => setState(() => _gains.fillRange(0, _gains.length, 0))
                : null,
            label: 'Flat draft',
          ),
          if (_applying)
            ConsoleButton(
              size: ConsoleButtonSize.regular,
              onPressed: _stopping
                  ? null
                  : () {
                      widget.store.cancelOutputPresetRecall();
                      setState(() => _stopping = true);
                    },
              label: _stopping ? 'Stopping…' : 'Stop after current write',
            )
          else
            ConsoleButton(
              size: ConsoleButtonSize.regular,
              onPressed: () => Navigator.pop(context),
              label: _finished ? 'Close' : 'Cancel',
            ),
          ConsoleButton(
            variant: ConsoleButtonVariant.primary,
            size: ConsoleButtonSize.regular,
            onPressed: _editable && _changed ? _apply : null,
            label: 'Apply',
          ),
        ],
      ),
    );
  }
}

class _GeqDraftPainter extends CustomPainter {
  final List<double> gains;
  final List<DestinationControlVm> bands;
  final double min;
  final double max;
  final int selected;
  final ConsolePalette palette;
  _GeqDraftPainter(
    this.gains,
    this.bands,
    this.min,
    this.max,
    this.selected,
    this.palette,
  );

  @override
  void paint(Canvas canvas, Size size) {
    canvas.drawRect(Offset.zero & size, Paint()..color = palette.well);
    double y(double value) => size.height * (max - value) / (max - min);
    final grid = Paint()
      ..color = palette.line
      ..strokeWidth = 1;
    for (var row = 1; row < 4; row++) {
      canvas.drawLine(
        Offset(0, size.height * row / 4),
        Offset(size.width, size.height * row / 4),
        grid,
      );
    }
    if (min <= 0 && max >= 0) {
      canvas.drawLine(Offset(0, y(0)), Offset(size.width, y(0)), grid);
    }
    final width = size.width / bands.length;
    final curve = Path();
    for (var i = 0; i < bands.length; i++) {
      final x = width * (i + .5);
      // Show each advertised band's permitted vertical span.
      canvas.drawLine(
        Offset(x, y(bands[i].min!)),
        Offset(x, y(bands[i].max!)),
        grid,
      );
      if (i == 0) {
        curve.moveTo(x, y(gains[i]));
      } else {
        curve.lineTo(x, y(gains[i]));
      }
    }
    canvas.drawPath(
      curve,
      Paint()
        ..color = palette.accent
        ..strokeWidth = 2
        ..style = PaintingStyle.stroke,
    );
    canvas.drawCircle(
      Offset(width * (selected + .5), y(gains[selected])),
      4,
      Paint()..color = palette.text,
    );
  }

  @override
  bool shouldRepaint(covariant _GeqDraftPainter oldDelegate) =>
      oldDelegate.palette != palette ||
      oldDelegate.selected != selected ||
      oldDelegate.min != min ||
      oldDelegate.max != max ||
      !identical(oldDelegate.bands, bands) ||
      !identical(oldDelegate.gains, gains);
}
