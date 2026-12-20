part of 'channel.dart';

Future<void> _reviewGain(
  BuildContext context,
  GainCompensationStore store,
  String name,
) async {
  final opened = store.openGainReview(allMonitors: true);
  try {
    await showDialog<void>(
      context: context,
      barrierDismissible: false,
      animationStyle: AnimationStyle.noAnimation,
      builder: (_) => opened
          ? ValueListenableBuilder<GainReview?>(
              valueListenable: store.gainReview,
              builder: (_, view, _) => _GainDialog(store, name, view),
            )
          : _GainDialog(store, name, null),
    );
  } finally {
    if (opened) store.closeGainReview();
  }
}

class _GainDialog extends StatefulWidget {
  final GainCompensationStore store;
  final String name;
  final GainReview? view;
  const _GainDialog(this.store, this.name, this.view);

  @override
  State<_GainDialog> createState() => _GainDialogState();
}

class _GainDialogState extends State<_GainDialog> {
  double? _selected;

  String _db(double db, {bool sign = false}) {
    final value = db == 0 ? '0' : db.toStringAsFixed(2);
    return '${sign && db > 0 ? '+' : ''}$value dB';
  }

  Widget _level(
    String label,
    String detail,
    double before,
    double? preview,
    double? confirmed,
  ) {
    final palette = ConsolePalette.of(context);
    final next = confirmed ?? preview;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Wrap(
            spacing: AppDesign.spaceSm,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              Text(label, style: AppDesign.type(15, weight: FontWeight.w600)),
              Text(detail, style: AppDesign.type(13, color: palette.mutedText)),
            ],
          ),
          const SizedBox(height: 4),
          FittedBox(
            fit: BoxFit.scaleDown,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Text(
                  _db(before),
                  style: AppDesign.type(16, color: palette.mutedText),
                ),
                const Padding(
                  padding: EdgeInsets.symmetric(horizontal: 10),
                  child: Icon(Icons.arrow_forward, size: 16),
                ),
                Text(
                  next == null ? '—' : _db(next),
                  style: AppDesign.type(
                    18,
                    color: palette.accent,
                    weight: FontWeight.w600,
                  ),
                ),
                if (confirmed != null) ...[
                  const SizedBox(width: 6),
                  Icon(
                    Icons.check,
                    size: 16,
                    color: palette.success,
                    semanticLabel: 'Verified',
                  ),
                ],
              ],
            ),
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final view = widget.view;
    final plan = view?.plan;
    final palette = ConsolePalette.of(context);
    final options = plan?.deltasDb ?? const <double>[];
    final step = options.contains(_selected) ? _selected : options.firstOrNull;
    final phase = view?.phase;
    final preview = view?.canApply == true ? step : null;
    final moving = view?.inFlight == true;
    final loading = phase == GainPhase.reading;
    final progress = plan == null
        ? null
        : '${view!.confirmed}/${plan.total} verified';
    final message = switch (phase) {
      GainPhase.reading => 'Checking signal path…',
      GainPhase.preview || GainPhase.confirmed => null,
      GainPhase.applying => 'Checking levels…',
      GainPhase.stopping => 'Stopping…',
      GainPhase.interrupted
          when plan != null && view?.confirmed == plan.total =>
        view?.message ?? 'Check signal path',
      GainPhase.interrupted =>
        progress == null ? 'Stopped' : 'Stopped · $progress',
      GainPhase.uncertain =>
        progress == null ? 'Check levels' : '$progress · Check levels',
      _ => view?.message ?? 'Input unavailable',
    };
    return PopScope(
      canPop: !moving,
      child: ConsoleDialog(
        maxWidth: 360,
        title: phase == GainPhase.confirmed
            ? 'Levels verified'
            : 'Gain compensation',
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (plan != null &&
                (preview != null ||
                    moving ||
                    phase == GainPhase.confirmed ||
                    phase == GainPhase.uncertain ||
                    phase == GainPhase.interrupted)) ...[
              _level(
                widget.name,
                '${plan.source} · ${plan.inputLabel}',
                plan.inputDb,
                preview == null ? null : plan.inputDb + preview,
                view?.inputDb,
              ),
              for (final monitor in plan.monitors) ...[
                Divider(height: 1, color: palette.line),
                _level(
                  monitor.destinationLabel,
                  monitor.tap,
                  monitor.sendDb,
                  preview == null ? null : monitor.sendDb - preview,
                  view?.sendDbFor(monitor),
                ),
              ],
              if (preview != null && options.length > 1)
                Wrap(
                  spacing: 8,
                  runSpacing: 6,
                  children: [
                    for (final delta in options)
                      Semantics(
                        selected: preview == delta,
                        child: TextButton(
                          style: TextButton.styleFrom(
                            backgroundColor: preview == delta
                                ? palette.accent
                                : palette.control,
                            foregroundColor: preview == delta
                                ? palette.onAccent
                                : palette.text,
                          ),
                          onPressed: () => setState(() => _selected = delta),
                          child: Text(_db(delta, sign: true)),
                        ),
                      ),
                  ],
                ),
            ],
            if (message != null)
              Semantics(
                liveRegion: true,
                child: Padding(
                  padding: const EdgeInsets.symmetric(vertical: 8),
                  child: Row(
                    children: [
                      if (moving || loading) ...[
                        const SizedBox.square(
                          dimension: 16,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        ),
                        const SizedBox(width: 10),
                      ],
                      Expanded(
                        child: Text(
                          message,
                          style: AppDesign.type(
                            15,
                            color: moving || loading
                                ? palette.text
                                : palette.amber,
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
          ],
        ),
        actions: [
          if (moving)
            ConsoleButton(
              label: 'Stop',
              size: ConsoleButtonSize.regular,
              onPressed: phase == GainPhase.applying
                  ? () => widget.store.stopGainReview(view!)
                  : null,
            )
          else
            ConsoleButton(
              label: loading || preview != null ? 'Cancel' : 'Done',
              size: ConsoleButtonSize.regular,
              onPressed: () => Navigator.pop(context),
            ),
          if (view != null &&
              (phase == GainPhase.stale || phase == GainPhase.refused))
            ConsoleButton(
              label: 'Review again',
              size: ConsoleButtonSize.regular,
              onPressed: () {
                setState(() => _selected = null);
                widget.store.refreshGainReview(view);
              },
            )
          else if (view != null && preview != null)
            ConsoleButton(
              label: plan != null && plan.monitors.length > 1
                  ? 'Apply ${plan.total} levels'
                  : 'Apply',
              variant: ConsoleButtonVariant.primary,
              size: ConsoleButtonSize.regular,
              onPressed: () => widget.store.applyGainReview(view, preview),
            ),
        ],
      ),
    );
  }
}
