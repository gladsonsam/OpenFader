part of 'eq_graph.dart';

/// The measured band and the review button are siblings of the graph's eager
/// gesture recognizer. Reviewing a peak cannot initiate a node drag or reset.
class _FeedbackHint extends StatefulWidget {
  final FeedbackEqStore? store;
  final AudioSpectrumFrame frame;
  final ChannelEqVm eq;
  final Size size;
  final List<double> response;
  final ValueChanged<int> onSelectBand;

  const _FeedbackHint({
    required this.store,
    required this.frame,
    required this.eq,
    required this.size,
    required this.response,
    required this.onSelectBand,
  });

  @override
  State<_FeedbackHint> createState() => _FeedbackHintState();
}

class _FeedbackHintState extends State<_FeedbackHint> {
  ValueNotifier<bool>? _review;
  double get _low =>
      widget.frame.bandEdgesHz[widget.frame.feedbackCandidateBin!];
  double get _high =>
      widget.frame.bandEdgesHz[widget.frame.feedbackCandidateBin! + 1];
  double get _center => math.sqrt(_low * _high);

  int? _nearestBell(ChannelEqVm eq) {
    if (!eq.on) return null;
    int? nearest;
    var distance = double.infinity;
    for (final band in eq.bands) {
      final f = band.fRange;
      final gain = band.gRange;
      if (!band.on ||
          band.type != EqFilterShape.bell.value ||
          f == null ||
          gain == null ||
          gain.first >= 0 ||
          _center < f.first ||
          _center > f.last ||
          !band.f.isFinite ||
          band.f <= 0) {
        continue;
      }
      final delta = math.log(band.f / _center).abs();
      if (delta < distance) {
        nearest = band.band;
        distance = delta;
      }
    }
    return nearest;
  }

  @override
  void didUpdateWidget(_FeedbackHint oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (_review == null) return;
    final a = oldWidget.frame, b = widget.frame;
    if (a.ch != b.ch ||
        a.source != b.source ||
        a.position != b.position ||
        a.epoch != b.epoch ||
        a.feedbackCandidateBin != b.feedbackCandidateBin ||
        !a.isFresh ||
        !listEquals(a.bandEdgesHz, b.bandEdgesHz) ||
        _nearestBell(oldWidget.eq) != _nearestBell(widget.eq)) {
      _invalidate();
    }
  }

  void _invalidate() {
    final review = _review;
    if (review == null || !review.value) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (identical(_review, review)) review.value = false;
    });
  }

  @override
  void dispose() {
    _invalidate();
    super.dispose();
  }

  String get _range => '${_low.round()}–${_high.round()} Hz';

  Future<void> _open() async {
    final frame = widget.frame;
    if (_review != null || !frame.isFresh) return;
    final band = _nearestBell(widget.eq);
    final store = widget.store;
    if (store != null && frame.feedbackCandidateId != null) {
      final select = await showFeedbackEq(context, store,
          frame: frame, selectBand: band);
      if (mounted && select && band != null && widget.frame.isFresh &&
          widget.frame.feedbackCandidateId == frame.feedbackCandidateId &&
          _nearestBell(widget.eq) == band) {
        widget.onSelectBand(band);
      }
      return;
    }
    final range = _range;
    final db = frame.binsDb[frame.feedbackCandidateBin!].toStringAsFixed(1);
    final review = _review = ValueNotifier(true);
    try {
      final select = await showDialog<bool>(
        context: context,
        animationStyle: AnimationStyle.noAnimation,
        builder: (dialog) => ValueListenableBuilder(
          valueListenable: review,
          builder: (context, current, _) => ConsoleDialog(
            title: 'Possible feedback',
            content: current
                ? Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Text(
                        '$range · $db dB',
                        style: AppDesign.type(18, weight: FontWeight.w600),
                      ),
                      Text('${frame.source} · ${frame.position}'),
                      const SizedBox(height: AppDesign.spaceSm),
                      const Text('A steady musical note can look similar.'),
                    ],
                  )
                : const Text('Signal changed. Check the live spectrum.'),
            actions: [
              ConsoleButton(
                label: 'Done',
                onPressed: () => Navigator.pop(dialog, false),
              ),
              if (current && band != null)
                ConsoleButton(
                  label: 'Select band $band',
                  variant: ConsoleButtonVariant.primary,
                  onPressed: () => Navigator.pop(dialog, true),
                ),
            ],
          ),
        ),
      );
      if (mounted &&
          select == true &&
          review.value &&
          band != null &&
          widget.frame.isFresh &&
          _nearestBell(widget.eq) == band) {
        widget.onSelectBand(band);
      }
    } finally {
      _review = null;
      review.dispose();
    }
  }

  Rect? _badgeRect(double center) {
    final size = widget.size;
    final width = math.min(80.0, size.width);
    final left = (center - width / 2).clamp(0.0, size.width - width);
    final handles = _eqNodePositions(widget.eq, size, widget.response).values;
    final radius = _handleRadius(size);
    // Prefer the top edge directly over the peak. Slide the badge around
    // crowded handles while keeping the indicator on the measured band.
    final offsets = <double>[
      left,
      for (final h in handles) ...[
        h.handle.dx - radius - width - 1,
        h.handle.dx + radius + 1,
      ],
    ]..sort((a, b) => (a - left).abs().compareTo((b - left).abs()));
    for (final x in offsets) {
      if (x < 0 || x + width > size.width) continue;
      for (final y in [0.0, size.height - AppDesign.touchTarget]) {
        final r = Rect.fromLTWH(x, y, width, AppDesign.touchTarget);
        if (handles.every((h) => !r.inflate(radius).contains(h.handle))) {
          return r;
        }
      }
    }
    return null;
  }

  @override
  Widget build(BuildContext context) {
    final size = widget.size;
    if (!widget.frame.isFresh ||
        _low < EqGraphGeom.fMin ||
        _high > EqGraphGeom.fMax ||
        size.width < AppDesign.touchTarget ||
        size.height < AppDesign.touchTarget) {
      return const SizedBox.shrink();
    }
    final palette = ConsolePalette.of(context);
    final x = size.width * EqGraphGeom.xOf(_center) / EqGraphGeom.w;
    final rect = _badgeRect(x);
    final anchor = rect == null ? x : x.clamp(rect.left + 6, rect.right - 6);
    final label = _center < 100
        ? '≈${_center.round()} Hz'
        : _center < 1000
        ? '≈${(_center / 10).round() * 10} Hz'
        : '≈${(_center / 1000).toStringAsFixed(1)} kHz';
    return Stack(
      children: [
        Positioned(
          left: x - 1,
          top: 0,
          bottom: 0,
          width: 2,
          child: IgnorePointer(
            child: ColoredBox(color: palette.amber.withValues(alpha: .7)),
          ),
        ),
        if (rect != null && anchor != x)
          Positioned(
            left: math.min(x, anchor),
            top: rect.center.dy,
            width: (x - anchor).abs(),
            height: 1,
            child: IgnorePointer(child: ColoredBox(color: palette.amber)),
          ),
        if (rect != null)
          Positioned.fromRect(
            rect: rect,
            child: Tooltip(
              message: 'Possible feedback · $_range',
              child: TextButton(
                key: ValueKey((
                  widget.frame.ch,
                  widget.frame.source,
                  widget.frame.position,
                  widget.frame.epoch,
                  _low,
                  _high,
                )),
                onPressed: _open,
                style: TextButton.styleFrom(
                  padding: EdgeInsets.zero,
                  foregroundColor: palette.amber,
                ),
                child: Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 6,
                    vertical: 3,
                  ),
                  decoration: BoxDecoration(
                    borderRadius: AppDesign.radius,
                    color: palette.panel,
                    border: Border.all(color: palette.amber),
                  ),
                  child: FittedBox(
                    fit: BoxFit.scaleDown,
                    child: Text(
                      label,
                      style: AppDesign.type(13, weight: FontWeight.w600),
                    ),
                  ),
                ),
              ),
            ),
          ),
      ],
    );
  }
}
