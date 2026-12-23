part of 'local_group.dart';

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

  /// The processor, where the group has more than one.
  Widget? _selector() {
    final fields = options?.fields;
    // Keeps its place until it is known what the inputs have.
    if (fields == null ? !reading : fields.length < 2) return null;
    final enabled = live && !busy && !finished && !dragging;
    return ConsoleSections(
      children: [
        Padding(
          padding: AppDesign.panelPadding,
          child: ConsoleChoicesRow<DynKind>(
            label: 'Processor',
            options: [
              for (final option in [DynKind.comp, DynKind.gate])
                if (fields == null || fields.containsKey(option))
                  (option, option == DynKind.comp ? 'Comp' : 'Gate'),
            ],
            selected: kind,
            onSelected: enabled ? (selected) => _read(selected) : null,
          ),
        ),
      ],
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
      return ConsoleKey(
        expand: true,
        label: by > 0 ? 'Raise' : 'Lower',
        semanticLabel: by > 0 ? 'Raise one step' : 'Lower one step',
        onPressed: dragging || to < 0 || to >= steps.length
            ? null
            : () {
                if (!dragging) adjust(to: position + by);
              },
      );
    }

    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: [
        if (values.length > 1)
          ConsoleSections(
            children: [
              Padding(
                padding: AppDesign.panelPadding,
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  spacing: AppDesign.spaceSm,
                  children: [
                    ConsoleSlider(
                      key: ObjectKey(shown),
                      headed: true,
                      label: 'Change',
                      semanticLabel: 'Threshold change',
                      text: _change(change),
                      format: (v) => _change(values[v.round()]),
                      value: position.toDouble(),
                      min: 0,
                      max: (values.length - 1).toDouble(),
                      increment: 1 / (values.length - 1),
                      fillFromStart: true,
                      resetValue: values.indexOf(0).toDouble(),
                      onChanged: (v) => adjust(touching: true, to: v.round()),
                      onChangeEnd: (_) => adjust(touching: false),
                    ),
                    Row(
                      spacing: AppDesign.spaceSm,
                      children: [
                        Expanded(child: nudge(-1)),
                        Expanded(child: nudge(1)),
                      ],
                    ),
                  ],
                ),
              ),
            ],
          ),
        ConsoleKey(
          key: ValueKey((shown, change)),
          label: change == 0 ? 'No change' : 'Apply ${_change(change)}',
          expand: true,
          on: enabled,
          tone: ConsoleKeyTone.accent,
          onPressed: enabled ? () => _apply(shown, change) : null,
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
      padding: const EdgeInsets.symmetric(
        horizontal: AppDesign.spaceMd,
        vertical: AppDesign.spaceSm,
      ),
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
              const SizedBox(width: AppDesign.spaceSm),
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
                              padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
                              child: Icon(
                                Icons.arrow_forward,
                                color: colors.mutedText,
                                size: AppDesign.removeIconSize,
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
                              padding: const EdgeInsets.only(left: AppDesign.spaceXs),
                              child: Icon(
                                verified
                                    ? Icons.check_circle_outline
                                    : uncertain
                                    ? Icons.help_outline
                                    : Icons.remove,
                                color: unchanged ? colors.mutedText : accent,
                                size: AppDesign.removeIconSize,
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
            const SizedBox(height: AppDesign.spaceSm),
            _track(shown.options.fields[shown.kind]!, before, before + delta, accent, colors),
          ],
        ],
      ),
    );
  }

  Widget _footer(ProcessorGroupCapture? shown, ConsolePalette colors) {
    if (writing) {
      return ConsoleKey(
        label: stopping ? 'Stopping' : 'Stop',
        icon: Icons.stop,
        expand: true,
        foreground: colors.readable(colors.mute),
        onPressed: stopping ? null : _back,
      );
    }
    if (finished || !live) {
      return ConsoleKey(
        label: 'Done',
        expand: true,
        onPressed: _back,
      );
    }
    if (shown == null) {
      return ConsoleKey(
        label: 'Read again',
        icon: Icons.refresh,
        expand: true,
        onPressed: _read,
      );
    }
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
      child: ConsoleToolPanelBody(
        title: 'Thresholds',
        busy: busy,
        leading: ConsoleIconButton(
          label: 'Back to groups',
          onPressed: writing ? null : _back,
          child: const Icon(Icons.arrow_back),
        ),
        end: const SizedBox.shrink(),
        endAir: 0,
        children: [
          ?_selector(),
          _GroupList(
            count: widget.inputs.length,
            row: (context, i) => _member(i, colors),
          ),
          if (status != null)
            _GroupNote(
              status,
              tone: live && result?.outcome == ProcessorGroupOutcome.verified
                  ? ConsoleTextTone.accent
                  : ConsoleTextTone.warning,
            ),
          Visibility.maintain(
            visible: !reading,
            child: _footer(review, colors),
          ),
        ],
      ),
    );
  }
}
