part of 'local_group.dart';

String _thresholdLabel(String? why) => switch (why) {
  null => 'Thresholds',
  'Thresholds unavailable' => why,
  _ => 'Thresholds · $why',
};

class _GroupThresholds extends StatefulWidget {
  final LocalGroupStore store;
  final LocalGroupMenu menu;
  final List<String> inputs;
  final VoidCallback back;

  const _GroupThresholds({required this.store, required this.menu, required this.inputs, required this.back});

  @override
  State<_GroupThresholds> createState() => _GroupThresholdsState();
}

class _GroupThresholdsState extends State<_GroupThresholds> {
  ProcessorGroupStore get store => widget.store.processorGroups;
  bool get live => widget.store.localGroupsCurrent(widget.menu);
  ProcessorGroupOptions? options;
  ProcessorGroupCapture? review;
  ProcessorGroupReceipt? receipt;
  String? warning;
  DynKind? kind;
  bool reading = false, writing = false, dragging = false, stopping = false;
  bool closing = false, unknown = false;
  bool get busy => reading || writing;
  bool get finished => unknown || receipt != null;
  List<double> steps = const [0];
  int position = 0;
  double get delta => steps[position];

  @override
  void initState() {
    super.initState();
    _read();
  }

  Future<void> _read([DynKind? requested]) async {
    if (!live || busy || dragging || closing || finished) return;
    setState(() {
      reading = true;
      if (requested != null) kind = requested;
      warning = null;
      review = null;
      position = 0;
      steps = const [0];
    });
    try {
      final available = requested == null || options == null
          ? await store.inspect(widget.menu, widget.inputs)
          : options!;
      if (!mounted || closing || !live) return;
      options = available;
      final next =
          kind ?? (available.fields.containsKey(DynKind.comp) ? DynKind.comp : available.fields.keys.first);
      kind = next;
      if (!available.fields.containsKey(next)) {
        warning = '${next.thresholdLabel} unavailable';
        return;
      }
      final fresh = await store.capture(available, next);
      if (!mounted || closing || !live) return;
      review = fresh;
      steps = [...fresh.deltas, 0]..sort();
      position = steps.indexOf(0);
      fresh.expired.then((_) {
        if (!mounted || closing || busy || finished || !identical(review, fresh)) return;
        setState(() {
          warning = 'Inputs changed or review expired';
          review = null;
          dragging = false;
        });
      });
    } on MonitorGroupException catch (e) {
      warning = e.message;
    } finally {
      if (mounted && !closing) setState(() => reading = false);
    }
  }

  Future<void> _apply(ProcessorGroupCapture shown, double change) async {
    if (busy ||
        dragging ||
        closing ||
        finished ||
        !live ||
        !identical(review, shown) ||
        change != delta ||
        change == 0 ||
        !store.current(shown)) {
      return;
    }
    setState(() => writing = true);
    try {
      receipt = await store.apply(shown, change);
    } on MonitorGroupException catch (e) {
      unknown = true;
      warning = e.message;
    } finally {
      if (mounted && !closing) setState(() => writing = false);
    }
  }

  void _back() {
    if (closing) return;
    if (writing) {
      if (!stopping) {
        setState(() => stopping = true);
        widget.store.stopLocalGroup(widget.menu);
      }
      return;
    }
    closing = true;
    widget.back();
  }

  Widget _selector() {
    final fields = options?.fields;
    final enabled = live && !busy && !finished && !dragging && fields != null;
    return Builder(
      builder: (anchor) => ConsoleButton(
        label: kind == DynKind.comp ? 'Comp' : kind?.thresholdLabel ?? 'Processor',
        icon: Icons.expand_more,
        onPressed: !enabled
            ? null
            : () async {
                final selected = await showAnchoredMenu<DynKind>(anchor, [
                  for (final option in [DynKind.comp, DynKind.gate])
                    PopupMenuItem(
                      value: option,
                      enabled: fields.containsKey(option),
                      child: Text(
                        fields.containsKey(option)
                            ? option.thresholdLabel
                            : '${option.thresholdLabel} unavailable',
                      ),
                    ),
                ]);
                if (mounted && selected != null && selected != kind && fields.containsKey(selected)) {
                  _read(selected);
                }
              },
      ),
    );
  }

  String _change(double db) => '${db > 0 ? "+" : ""}${_db(db)} dB';
  String _db(double amount) => amount == amount.truncate() ? amount.toStringAsFixed(0) : amount.toString();

  Widget _adjust(ProcessorGroupCapture shown, ConsolePalette colors) {
    final change = delta, values = steps;
    void adjust({int? to, bool? touching}) {
      if (!mounted || busy || closing || finished || !live || !identical(review, shown)) return;
      setState(() {
        if (touching != null) dragging = touching;
        if (to != null) position = to.clamp(0, values.length - 1);
      });
    }

    final enabled = change != 0 && !dragging && store.current(shown);
    Widget nudge(int by) {
      final to = position + by;
      return ConsoleIconButton(
        label: by > 0 ? 'Raise one step' : 'Lower one step',
        onPressed: dragging || to < 0 || to >= steps.length
            ? null
            : () {
                if (!dragging) adjust(to: position + by);
              },
        child: Icon(by > 0 ? Icons.add : Icons.remove, size: 19),
      );
    }

    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        Row(
          children: [
            nudge(-1),
            Expanded(
              child: Semantics(
                label: 'Threshold change',
                child: Slider(
                  key: ObjectKey(shown),
                  max: (steps.length - 1).toDouble(),
                  value: position.toDouble(),
                  label: _change(change),
                  semanticFormatterCallback: (v) => _change(values[v.round()]),
                  activeColor: colors.accent,
                  inactiveColor: colors.control,
                  onChangeStart: (_) => adjust(touching: true),
                  onChanged: (v) => adjust(to: v.round()),
                  onChangeEnd: (_) => adjust(touching: false),
                ),
              ),
            ),
            nudge(1),
          ],
        ),
        SizedBox(
          width: double.infinity,
          child: ConsoleButton(
            key: ValueKey((shown, change)),
            label: change == 0 ? 'Adjust threshold' : 'Apply ${_change(change)}',
            variant: enabled ? ConsoleButtonVariant.primary : ConsoleButtonVariant.secondary,
            onPressed: enabled ? () => _apply(shown, change) : null,
          ),
        ),
      ],
    );
  }

  Widget _track(ParameterGrid grid, double before, double next, Color accent, ConsolePalette colors) {
    final a = grid.position(before), b = grid.position(next);
    return SizedBox(
      height: 6,
      child: LayoutBuilder(
        builder: (context, bounds) {
          final width = math.max(0.0, bounds.maxWidth - 3);
          return Stack(
            children: [
              Positioned(left: 0, right: 0, top: 2, height: 2, child: ColoredBox(color: colors.control)),
              if (a != b) ...[
                Positioned(
                  left: math.min(a, b) * width,
                  width: (a - b).abs() * width,
                  top: 2,
                  height: 2,
                  child: ColoredBox(color: accent),
                ),
                Positioned(
                  left: a * width,
                  width: 2,
                  height: 6,
                  child: ColoredBox(color: colors.mutedText),
                ),
              ],
              Positioned(
                left: b * width,
                width: 3,
                height: 6,
                child: ColoredBox(color: accent),
              ),
            ],
          );
        },
      ),
    );
  }

  Widget _member(int index, ConsolePalette colors) {
    final key = widget.inputs[index], title = widget.menu.label(key);
    final shown = live || finished ? review : null;
    final verified = index < (receipt?.confirmed ?? 0);
    final uncertain = unknown || receipt?.pending == key;
    final unchanged = finished && !verified && !uncertain;
    final accent = verified
        ? colors.accent
        : uncertain
        ? colors.amber
        : delta == 0
        ? colors.text
        : colors.accent;
    final before = shown?.before[index];
    final moved = delta != 0 && (!finished || verified);
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 9),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Expanded(
                flex: 2,
                child: Text(
                  title,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: mixerType(context, 14),
                ),
              ),
              const SizedBox(width: 8),
              if (before != null)
                Flexible(
                  flex: 3,
                  child: Align(
                    alignment: Alignment.centerRight,
                    child: FittedBox(
                      fit: BoxFit.scaleDown,
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Text(
                            _db(before),
                            style: mixerType(
                              context,
                              13,
                              color: moved || finished ? colors.mutedText : colors.text,
                            ),
                          ),
                          if (moved) ...[
                            Padding(
                              padding: const EdgeInsets.symmetric(horizontal: 6),
                              child: Icon(
                                Icons.arrow_forward,
                                color: colors.mutedText,
                                size: 15,
                                semanticLabel: 'to',
                              ),
                            ),
                            Text(
                              _db(before + delta),
                              style: mixerType(context, 14, weight: FontWeight.w600, color: accent),
                            ),
                          ],
                          Text(' dB', style: mixerType(context, 12, color: colors.mutedText)),
                          if (finished)
                            Padding(
                              padding: const EdgeInsets.only(left: 6),
                              child: Icon(
                                verified
                                    ? Icons.check_circle_outline
                                    : uncertain
                                    ? Icons.help_outline
                                    : Icons.remove,
                                color: unchanged ? colors.mutedText : accent,
                                size: 17,
                                semanticLabel: verified
                                    ? 'Verified'
                                    : uncertain
                                    ? 'Check input'
                                    : 'Not moved',
                              ),
                            ),
                        ],
                      ),
                    ),
                  ),
                ),
            ],
          ),
          if (shown != null && before != null && !uncertain && !unchanged) ...[
            const SizedBox(height: 6),
            _track(shown.options.fields[shown.kind]!, before, before + delta, accent, colors),
          ],
        ],
      ),
    );
  }

  Widget _footer(ProcessorGroupCapture? shown, ConsolePalette colors) {
    if (writing) {
      return ConsoleButton(
        label: stopping ? 'Stopping' : 'Stop',
        icon: Icons.stop,
        variant: ConsoleButtonVariant.destructive,
        onPressed: stopping ? null : _back,
      );
    }
    if (finished || !live) return ConsoleButton(label: 'Done', onPressed: _back);
    if (shown == null) return ConsoleButton(label: 'Read again', icon: Icons.refresh, onPressed: _read);
    return _adjust(shown, colors);
  }

  @override
  Widget build(BuildContext context) {
    final colors = ConsolePalette.of(context), result = receipt;
    final count = result?.confirmed;
    final status = !live
        ? 'Mix changed. Reopen groups'
        : warning ??
              switch (result?.outcome) {
                ProcessorGroupOutcome.verified => '$count verified',
                ProcessorGroupOutcome.uncertain => '$count verified · Check highlighted input',
                ProcessorGroupOutcome.partial => '$count verified · Check inputs',
                ProcessorGroupOutcome.rejected => stopping ? 'Stopped' : 'Review changed · No write',
                null => null,
              };
    return PopScope(
      canPop: false,
      onPopInvokedWithResult: (popped, _) {
        if (!popped) _back();
      },
      child: Column(
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(0, 4, 10, 4),
            child: Row(
              children: [
                ConsoleIconButton(
                  label: 'Back to groups',
                  onPressed: writing ? null : _back,
                  child: const Icon(Icons.arrow_back, size: 21),
                ),
                Expanded(
                  child: Text(
                    'Thresholds',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: mixerType(context, 16, weight: FontWeight.w600),
                  ),
                ),
                Flexible(child: _selector()),
              ],
            ),
          ),
          SizedBox(
            height: 2,
            child: busy
                ? LinearProgressIndicator(color: colors.accent)
                : Divider(height: 1, color: colors.line),
          ),
          if (status != null)
            Padding(
              padding: const EdgeInsets.fromLTRB(14, 8, 14, 2),
              child: Semantics(
                liveRegion: true,
                child: Text(
                  status,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: mixerType(
                    context,
                    13,
                    color: live && result?.outcome == ProcessorGroupOutcome.verified
                        ? colors.accent
                        : colors.amber,
                  ),
                ),
              ),
            ),
          Expanded(
            child: ListView.builder(
              padding: const EdgeInsets.symmetric(vertical: 5),
              itemCount: widget.inputs.length,
              itemBuilder: (context, i) => _member(i, colors),
            ),
          ),
          if (!reading)
            Padding(
              padding: const EdgeInsets.fromLTRB(12, 0, 12, 12),
              child: SizedBox(width: double.infinity, child: _footer(review, colors)),
            ),
        ],
      ),
    );
  }
}
