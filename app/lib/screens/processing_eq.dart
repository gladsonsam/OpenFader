part of 'channel.dart';

enum _RtaView { overlay, spectrograph, off, settings }

typedef _RtaChoice = ({SpectrumSelection receipt, String position});

class _EqTab extends StatefulWidget {
  final ChannelStore store;
  final ValueChanged<ChannelFocus> onFocus;
  const _EqTab({required this.store, required this.onFocus});
  @override
  State<_EqTab> createState() => _EqTabState();
}

class _EqTabState extends State<_EqTab> {
  _RtaView _view = _RtaView.overlay;
  bool _loadedView = false;
  bool _sawMeasurement = false;

  /// What the analyzer key said last. The next channel shows it until its own
  /// analyzer answers, so the key does not blink on every change.
  static (int, String)? _lastLive;
  Timer? _settling;
  int? _displaySession;
  AudioSpectrumHistory _history = const AudioSpectrumHistory.empty();
  (int, String)? _spectrumSession;
  int _rangeDb = 90;
  int _displayGain = 0;
  bool get _showRta => _view != _RtaView.off;
  Object get _viewKey => ('eq-analyzer', widget.store.connectionEpoch);

  void _followSpectrumSession() {
    final store = widget.store;
    if (_displaySession != store.connectionEpoch) {
      _displaySession = store.connectionEpoch;
      _sawMeasurement = false;
      _history = const AudioSpectrumHistory.empty();
    }
    final session = _showRta && store.canTargetSpectrum
        ? (store.connectionEpoch, store.stripKey)
        : null;
    if (_spectrumSession == session) return;
    _spectrumSession = session;
    _history = const AudioSpectrumHistory.empty();
    store.setChannelSpectrumActive(session != null, owner: this);
  }

  // Listen to the shell's measured-frame notifier. Ordinary EQ rebuilds and
  // the separate synthetic display feed never append spectrograph rows.
  void _captureSpectrum() {
    final frame = widget.store.audioSpectrum.value;
    if (frame != null && frame.isFresh) _sawMeasurement = true;
    if (_view == _RtaView.spectrograph) _history = _history.include(frame);
  }

  void _setView(_RtaView next) {
    if (next == _view) return;
    PageStorage.maybeOf(context)
        ?.writeState(context, next, identifier: _viewKey);
    setState(() {
      _view = next;
      _history = const AudioSpectrumHistory.empty();
    });
    widget.store.resetAudioSpectrumPeaks();
    _followSpectrumSession();
    _captureSpectrum();
  }

  // Only the plot's vertical scale changes. Measured bins, peak holds and
  // feedback candidates stay in their original engineering units.
  Widget _displayControls(BuildContext dialog, bool Function() active) =>
      StatefulBuilder(
        builder: (context, refresh) {
          Widget choice(String label, int current, List<int> values,
                  ValueChanged<int> change,
                  {String Function(int)? show}) =>
              PopupMenuButton<int>(
                popUpAnimationStyle: AnimationStyle.noAnimation,
                initialValue: current,
                tooltip: label,
                color: ConsolePalette.of(context).processingPanel,
                onSelected: (value) {
                  if (!active() || !dialog.mounted || !context.mounted) return;
                  setState(() => change(value));
                  refresh(() {});
                },
                itemBuilder: (_) => [
                  for (final v in values)
                    PopupMenuItem(
                        value: v, child: Text(show?.call(v) ?? '$v dB')),
                ],
                child: _ProcessingButton(
                    label: '$label  ${show?.call(current) ?? '$current dB'}',
                    enabled: true),
              );
          return ConsoleActionGroup(children: [
            choice('Range', _rangeDb, const [30, 60, 90],
                (v) => _rangeDb = v),
            choice('Display gain', _displayGain, const [-12, 0, 12, 24],
                (v) => _displayGain = v),
            choice(
                'Peak hold',
                widget.store.spectrumPeakHold,
                AudioSpectrumPeaks.holdSeconds,
                widget.store.setSpectrumPeakHold,
                show: (v) => switch (v) {
                      0 => 'Off',
                      AudioSpectrumPeaks.untilReset => 'Until reset',
                      _ => '$v s',
                    }),
          ]);
        },
      );

  @override
  void initState() {
    super.initState();
    widget.store.addListener(_followSpectrumSession);
    widget.store.audioSpectrum.addListener(_captureSpectrum);
    _settling = Timer(const Duration(seconds: 1), () {
      if (mounted) setState(() {});
    });
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_loadedView) return;
    _loadedView = true;
    final saved =
        PageStorage.maybeOf(context)?.readState(context, identifier: _viewKey);
    if (saved is _RtaView) _view = saved;
    _followSpectrumSession();
    _captureSpectrum();
  }

  @override
  void dispose() {
    _settling?.cancel();
    widget.store.removeListener(_followSpectrumSession);
    widget.store.audioSpectrum.removeListener(_captureSpectrum);
    if (_spectrumSession != null) {
      widget.store.setChannelSpectrumActive(false, owner: this);
    }
    super.dispose();
  }

  Widget _analyzerMenu(BuildContext context) {
    final store = widget.store;
    final frame = store.audioSpectrum.value;
    final measured = frame != null && frame.isFresh;
    final demo = store.spectrum.value.isNotEmpty;
    if (!measured && !demo && !store.canTargetSpectrum && !_sawMeasurement) {
      return const SizedBox.shrink();
    }
    final epoch = store.connectionEpoch;
    final access = store.controlAccessEpoch;
    final key = store.stripKey;
    final selection = store.spectrumSelection;
    final source = _showRta ? store.spectrumSource(this) : null;
    final display = measured || _sawMeasurement || store.canTargetSpectrum;
    bool current() => mounted && widget.store == store &&
        store.connectionEpoch == epoch &&
        store.controlAccessEpoch == access &&
        store.stripKey == key;
    final palette = ConsolePalette.of(context);
    final active = _showRta && (measured || demo);
    final resume = _showRta && !active ? store.spectrumResumeToken(this) : null;
    final last = _lastLive;
    // The analyzer needs a moment to follow to this channel.
    final kept = _showRta && !active && _settling?.isActive == true
        ? last?.$1 == epoch
              ? last!.$2
              : 'RTA'
        : null;
    final label = kept ?? (!_showRta
        ? 'RTA off'
        : !active
            ? resume != null
                ? 'RTA paused'
                : 'RTA idle'
            : frame?.isShared == true || store.spectrumNotice != null
                ? 'RTA shared'
                : selection == null
                    ? 'RTA'
                    : 'RTA ${selection.position.replaceFirst(' EQ', '')}');
    if (active) _lastLive = (epoch, label);
    return PopupMenuButton<Object>(
        key: ValueKey((epoch, access, key)),
        popUpAnimationStyle: AnimationStyle.noAnimation,
        color: palette.processingPanel,
        tooltip: measured
            ? '${frame.label} · ${frame.position}'
            : store.spectrumNotice ?? label,
        initialValue: _view,
        onSelected: (view) {
          if (!current()) return;
          if (view is int && _showRta && view == resume) {
            store.resumeSpectrum(view, owner: this);
            return;
          }
          if (view is SpectrumSourceView) {
            if (view != store.spectrumSource(this)) return;
            _showSourcePicker(context, store, this, view, current);
            return;
          }
          if (view is _RtaChoice) {
            store.setSpectrumPosition(view.receipt, view.position, owner: this);
            return;
          }
          if (view is! _RtaView) return;
          if (view != _RtaView.settings) {
            _setView(view);
            return;
          }
          showConsoleDialog<void>(
            context,
            builder: (dialog) => ConsoleDialog(
              title: 'Analyzer',
              content: ListenableBuilder(
                listenable: store,
                builder: (_, _) => current()
                    ? Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          if (display) _displayControls(dialog, current),
                          if (store.rtaSettings.isNotEmpty) ...[
                            const SizedBox(height: 12),
                            const ConsoleText('Shared RTA',
                                role: ConsoleTextRole.controlLabel),
                            const SizedBox(height: 6),
                            _RtaSettings(store: store),
                          ],
                        ],
                      )
                    : const ConsoleText('RTA unavailable',
                        role: ConsoleTextRole.body),
              ),
              actions: [
                ConsoleButton(
                    label: 'Done',
                    variant: ConsoleButtonVariant.primary,
                    size: ConsoleButtonSize.regular,
                    onPressed: () => Navigator.pop(dialog)),
              ],
            ),
          );
        },
        itemBuilder: (_) => [
              if (resume != null) ...[
                PopupMenuItem(
                    value: resume,
                    child: _rtaRow('Resume RTA', Icons.refresh)),
                const PopupMenuDivider(),
              ],
              if (source != null)
                PopupMenuItem(
                  value: source,
                  child: _rtaRow('Source', Icons.push_pin_outlined),
                ),
              PopupMenuItem(
                  value: _RtaView.overlay, child: _rtaRow('Spectrum')),
              if (display)
                PopupMenuItem(
                    value: _RtaView.spectrograph,
                    child: _rtaRow('Spectrograph')),
              PopupMenuItem(value: _RtaView.off, child: _rtaRow('Off')),
              if (_showRta && selection != null) ...[
                const PopupMenuDivider(),
                for (final position in selection.choices)
                  PopupMenuItem(
                      value: (receipt: selection, position: position),
                      child: Semantics(
                          checked: position == selection.position,
                          child: _rtaRow(
                              '${position[0].toUpperCase()}${position.substring(1)}',
                              position == selection.position
                                  ? Icons.check
                                  : null))),
              ] else if (_showRta && !active && store.spectrumNotice != null)
                PopupMenuItem(
                    enabled: false, child: _rtaRow(store.spectrumNotice!)),
              if (display || store.rtaSettings.isNotEmpty) ...[
                const PopupMenuDivider(),
                PopupMenuItem(
                    value: _RtaView.settings, child: _rtaRow('Settings')),
              ],
            ],
        // One width for every state, so its neighbours stay in place.
        child: Container(
            width: AppDesign.touchTarget * 3,
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceSm),
            child: Row(mainAxisAlignment: MainAxisAlignment.center, children: [
              Icon(
                  _view == _RtaView.spectrograph
                      ? Icons.gradient
                      : Icons.graphic_eq,
                  color: active || kept != null ? palette.accent : palette.mutedText,
                  size: 19),
              const SizedBox(width: AppDesign.spaceXs),
              Flexible(
                  child: ConsoleFitText([label],
                      style: consoleTextStyle(
                          context, ConsoleTextRole.smallLabel))),
              Icon(Icons.arrow_drop_down, color: palette.mutedText, size: 18),
            ])));
  }

  /// One line of the analyzer menu. The names start in line with each other.
  Widget _rtaRow(String label, [IconData? icon]) => Row(children: [
        SizedBox(
            width: AppDesign.iconSize,
            child: icon == null ? null : Icon(icon, size: AppDesign.iconSize)),
        const SizedBox(width: AppDesign.spaceSm),
        Expanded(child: Text(label)),
      ]);

  void _pick(int band) {
    widget.store.selectEqBand(band);
    widget.onFocus(eqFreqFocus(widget.store, band));
  }

  // --- value tiles ---------------------------------------------------------

  String _hz(double f) {
    if (f >= 1000) {
      final k = (f / 1000).toStringAsFixed(2);
      return k.replaceFirst(RegExp(r'\.?0+$'), '');
    }
    return f >= 100
        ? f.toStringAsFixed(0)
        : f.toStringAsFixed(1).replaceFirst(RegExp(r'\.0$'), '');
  }

  String _hzUnit(double f) => f >= 1000 ? 'kHz' : 'Hz';

  /// True when the selected shape is a shelf that has no Q on this provider.
  bool _qUnused(EqBandVm band) {
    final value = band.typeControlValue ?? band.type;
    if (band.shelfUsesQ) return false;
    return band.typeChoices.any((choice) =>
        choice.value == value && choice.label.toLowerCase().contains('shelf'));
  }

  /// The same guarded gesture as a drag on the graph.
  _TileDrag? _bandDrag(EqBandVm band,
      EqBandVm? Function(EqGesture, double) move, ChannelFocus Function() focus) {
    final motion = widget.store.beginEqGesture(band);
    if (motion == null) return null;
    return (
      move: (v) {
        if (move(motion, v) == null) return false;
        widget.onFocus(focus());
        return true;
      },
      finish: motion.finish,
      cancel: () => motion.finish(cancel: true),
    );
  }

  Widget _freqTile(EqBandVm band, Color color) {
    final leaf = 'eq${band.band}_f';
    final captured = widget.store.linkedEditContext(leaf);
    final range = band.fRange;
    return _EqValueTile(
        icon: const Icon(Icons.swap_horiz),
        label: 'Band ${band.band} frequency',
        text: _hz(band.f),
        unit: _hzUnit(band.f),
        value: band.f,
        min: range?.first ?? 0,
        max: range?.last ?? 1,
        color: color,
        enabled: range != null,
        unavailableReason: 'Not available now',
        onFocus: () {
          _pick(band.band);
          widget.onFocus(eqFreqFocus(widget.store, band.band));
        },
        beginDrag: () => _bandDrag(
            band, (motion, v) => motion.move(f: v),
            () => eqFreqFocus(widget.store, band.band)),
        onChanged: (v) {
          if (captured != widget.store.linkedEditContext(leaf)) return;
          widget.store.setEqParam(band.band, 'f', v);
          widget.onFocus(eqFreqFocus(widget.store, band.band));
        });
  }

  Widget _gainTile(EqBandVm band, Color color) {
    final leaf = 'eq${band.band}_g';
    final captured = widget.store.linkedEditContext(leaf);
    final range = band.gRange;
    final min = range?.first ?? 0;
    final max = range?.last ?? 1;
    return _EqValueTile(
        icon: const Icon(Icons.swap_vert),
        label: 'Band ${band.band} gain',
        text: '${band.g > 0 ? '+' : ''}${band.g.toStringAsFixed(1)}',
        unit: 'dB',
        value: band.g,
        min: min,
        max: max,
        bipolar: min < 0 && max > 0,
        color: color,
        enabled: range != null,
        unavailableReason: 'Not available now',
        resetValue: range != null && min <= 0 && max >= 0 ? 0 : null,
        onFocus: () {
          _pick(band.band);
          widget.onFocus(_eqGainFocus(widget.store, band.band));
        },
        beginDrag: () => _bandDrag(
            band, (motion, v) => motion.move(g: v),
            () => _eqGainFocus(widget.store, band.band)),
        onChanged: (v) {
          if (captured != widget.store.linkedEditContext(leaf)) return;
          widget.store.setEqParam(band.band, 'g', v);
          widget.onFocus(_eqGainFocus(widget.store, band.band));
        });
  }

  Widget _qTile(EqBandVm band, Color color) {
    final leaf = 'eq${band.band}_q';
    final captured = widget.store.linkedEditContext(leaf);
    final range = band.qRange;
    final unused = _qUnused(band);
    final nativeDefault =
        widget.store.paramMetadata('eq${band.band}_q')?['default'];
    return _EqValueTile(
        icon: const EqShapeGlyph(EqGlyph.bandwidth, size: AppDesign.iconSize),
        label: 'Band ${band.band} Q',
        text: band.q.toStringAsFixed(1),
        unit: '',
        value: band.q,
        min: range?.first ?? 0,
        max: range?.last ?? 1,
        color: color,
        enabled: range != null && !unused,
        unavailableReason: unused
            ? 'Fixed for this shape'
            : 'Not available now',
        resetValue: nativeDefault is num && nativeDefault.isFinite
            ? nativeDefault.toDouble()
            : null,
        onFocus: () {
          _pick(band.band);
          widget.onFocus(_eqQFocus(widget.store, band.band));
        },
        beginDrag: () => _bandDrag(
            band, (motion, v) => motion.move(q: v),
            () => _eqQFocus(widget.store, band.band)),
        onChanged: (v) {
          if (captured != widget.store.linkedEditContext(leaf)) return;
          widget.store.setEqParam(band.band, 'q', v);
          widget.onFocus(_eqQFocus(widget.store, band.band));
        });
  }

  // --- shape keys ----------------------------------------------------------

  /// The shapes of a band, three in a row.
  List<Widget> _shapeKeys(EqBandVm band, Color color) {
    final value = band.typeControlValue ?? band.type;
    final leaf = 'eq${band.band}_type';
    final store = widget.store;
    Object token() => (store.stripKey, store.connectionEpoch,
        store.controlAccessEpoch, leaf, store.paramNum(leaf),
        store.linkedEditContext(leaf));
    final captured = token();
    final enabled = value != null && store.supports(leaf);
    final first = band.band == _eq.bands.first.band;
    final last = band.band == _eq.bands.last.band;
    Widget key(ParameterChoice choice) {
      final glyph = eqGlyphFor(choice.label, first: first, last: last);
      return ConsoleKey(
          section: true,
          label: choice.label,
          semanticLabel: 'Band ${band.band} ${choice.label}',
          toggle: true,
          on: value == choice.value,
          onColor: color,
          glyph: glyph == null ? null : EqShapeGlyph(glyph),
          unavailableReason: 'Shape is read only on this mixer',
          onPressed: enabled
              ? () {
                  if (captured == token() && store.supports(leaf)) {
                    store.setEqBandType(band.band, choice.value.toInt());
                  }
                }
              : null);
    }

    final perRow = math.min(_shapesPerRow, band.typeChoices.length);
    return [
      for (var i = 0; i < band.typeChoices.length; i += perRow)
        ConsoleSectionRow(children: [
          for (var k = i; k < i + perRow; k++)
            Expanded(
                child: k < band.typeChoices.length
                    ? key(band.typeChoices[k])
                    : const SizedBox()),
        ]),
    ];
  }

  static const _shapesPerRow = 3;

  /// The shape of a band as one key that opens the others.
  Widget _shapeKey(EqBandVm band, Color color) {
    final value = band.typeControlValue ?? band.type;
    final leaf = 'eq${band.band}_type';
    final store = widget.store;
    Object token() => (store.stripKey, store.connectionEpoch,
        store.controlAccessEpoch, leaf, store.paramNum(leaf),
        store.linkedEditContext(leaf));
    final captured = token();
    final shown =
        band.typeChoices.where((choice) => choice.value == value).firstOrNull;
    Widget face(ParameterChoice choice) {
      final glyph = eqGlyphFor(choice.label,
          first: band.band == _eq.bands.first.band,
          last: band.band == _eq.bands.last.band);
      return Row(
          mainAxisSize: MainAxisSize.min,
          spacing: AppDesign.spaceSm,
          children: [
            if (glyph != null) EqShapeGlyph(glyph),
            Flexible(
                child: ConsoleShrink(child: Text(choice.label,
                    maxLines: 1, overflow: TextOverflow.ellipsis))),
          ]);
    }

    return Builder(
        builder: (anchor) => ConsoleKey(
            section: true,
            label: 'Shape',
            semanticLabel: 'Band ${band.band} shape, ${shown?.label ?? '–'}',
            unavailableReason: 'Shape is read only on this mixer',
            glyph: Row(mainAxisSize: MainAxisSize.min, children: [
              Flexible(child: shown == null ? const Text('–') : face(shown)),
              const Icon(Icons.arrow_drop_down, size: AppDesign.iconSize),
            ]),
            onPressed: value == null || !store.supports(leaf)
                ? null
                : () async {
                    final picked = await showAnchoredMenu<double>(anchor, [
                      for (final choice in band.typeChoices)
                        PopupMenuItem(
                            value: choice.value.toDouble(),
                            child: IconTheme.merge(
                                data: IconThemeData(
                                    color: choice.value == value
                                        ? color
                                        : null),
                                child: face(choice))),
                    ]);
                    if (picked != null &&
                        mounted &&
                        captured == token() &&
                        store.supports(leaf)) {
                      store.setEqBandType(band.band, picked.toInt());
                    }
                  }));
  }

  /// What a phone on its side has under the graph: one row for the bands and
  /// one for the values of the open band.
  List<Widget> _sidewaysRows(EqBandVm? band, bool hasHpf) {
    final eq = _eq;
    if (eq.selectedBand == 0 && hasHpf) {
      return [_selector(eq, hasHpf), ..._hpfSections(alone: true)];
    }
    if (band == null) return [_selector(eq, hasHpf)];
    final color = ConsolePalette.of(context).bandColor(band.band);
    return [
      _selector(eq, hasHpf),
      ConsoleSectionRow(height: _EqValueTile.heightOf(context), children: [
        for (final tile in _tiles(band, color)) Expanded(child: tile),
      ]),
    ];
  }

  List<Widget> _sidewaysKeys(EqBandVm? band, bool hasHpf) {
    if (band == null || _eq.selectedBand == 0 && hasHpf) return const [];
    final color = ConsolePalette.of(context).bandColor(band.band);
    final leaf = 'eq${band.band}_on';
    return [
      if (widget.store.paramBool(leaf) != null && widget.store.supports(leaf))
        ConsoleKey(
            section: true,
            label: 'Band ${band.band}',
            toggle: true,
            on: band.on,
            onColor: color,
            onPressed: () => widget.store.setEqBandOn(band.band, !band.on)),
      if (band.typeChoices.isNotEmpty) _shapeKey(band, color),
    ];
  }

  List<Widget> _tiles(EqBandVm band, Color color) => [
        for (final (range, leaf, tile) in [
          (band.fRange, 'f', _freqTile),
          (band.gRange, 'g', _gainTile),
          (band.qRange, 'q', _qTile),
        ])
          if (range != null ||
              widget.store.paramApplies('eq${band.band}_$leaf'))
            tile(band, color),
      ];

  // --- panels --------------------------------------------------------------

  /// Full-width band-colour header; the surface supplies "Band" context.
  Widget _header(String title, Color color,
      {bool on = true, VoidCallback? onTap, String? semanticsLabel}) {
    final p = ConsolePalette.of(context);
    final fill = on ? color : color.withValues(alpha: .35);
    final bar = Container(
        constraints: const BoxConstraints(minHeight: AppDesign.touchTarget),
        alignment: Alignment.center,
        color: fill,
        child: ConsoleShrink(child: Text(title,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: consoleTextStyle(context, ConsoleTextRole.sectionTitle,
                weight: FontWeight.w700)
                .copyWith(color: on ? p.inkOn(color) : p.text))));
    if (onTap == null) return bar;
    return Semantics(
        button: true,
        container: true,
        excludeSemantics: true,
        toggled: on,
        label: semanticsLabel ?? title,
        onTap: onTap,
        child: GestureDetector(
            behavior: HitTestBehavior.opaque, onTap: onTap, child: bar));
  }

  /// A band beside the others.
  Widget _bandPanel(int band, List<Widget> sections) => ConsoleSections(
      selected: _eq.selectedBand == band, children: sections);

  /// The room of shape keys that other bands have and this one does not.
  Widget _noShapes(int rows) => SizedBox(
      height: rows * (ConsoleSectionRow.heightOf(context) + 1) - 1);

  int get _shapeRows => _eq.bands.fold(
      0,
      (rows, band) =>
          math.max(rows, (band.typeChoices.length / _shapesPerRow).ceil()));

  /// [alone] when a selector over it already names the band.
  List<Widget> _bandSections(EqBandVm band, {required bool alone}) {
    final p = ConsolePalette.of(context);
    final color = p.bandColor(band.band);
    final leaf = 'eq${band.band}_on';
    // Unsupported native bypass is not an action on this provider.
    final editable =
        widget.store.paramBool(leaf) != null && widget.store.supports(leaf);
    return [
      if (!alone || editable)
        _header('Band ${band.band}', color,
            on: band.on,
            semanticsLabel:
                'Band ${band.band} ${band.on ? 'on, bypass' : 'bypassed, enable'}',
            onTap: editable
                ? () => widget.store.setEqBandOn(band.band, !band.on)
                : null),
      if (band.typeChoices.isNotEmpty)
        ..._shapeKeys(band, color)
      else if (!alone && _shapeRows > 0)
        _noShapes(_shapeRows),
      ..._tiles(band, color),
    ];
  }

  List<Widget> _hpfSections({required bool alone}) {
    final store = widget.store;
    final eq = _eq;
    final color = ConsolePalette.of(context).bandColor(0);
    final range = eq.hpfRange;
    final bypass = store.inputStageContext('hpf_on');
    final frequency = store.inputStageContext('hpf_freq');
    void setHpf(double v) {
      if (frequency != store.inputStageContext('hpf_freq')) return;
      store.setEqParam(0, 'f', v);
      widget.onFocus(eqFreqFocus(store, 0));
    }

    final height = alone
        ? _EqValueTile.heightOf(context)
        : AppDesign.touchTarget;
    final tile = _EqValueTile(
        icon: const Icon(Icons.swap_horiz),
        label: 'HPF frequency',
        text: _hz(eq.hpfF),
        unit: _hzUnit(eq.hpfF),
        value: eq.hpfF,
        min: range?.first ?? 0,
        max: range?.last ?? 1,
        color: color,
        enabled: range != null,
        unavailableReason: 'Not available now',
        onFocus: () {
          _pick(0);
          widget.onFocus(eqFreqFocus(store, 0));
        },
        // A guarded edit waits for its readback: send it on release.
        beginDrag: () {
          if (frequency == null) return null;
          double? last;
          return (
            move: (v) {
              last = v;
              return frequency == store.inputStageContext('hpf_freq');
            },
            finish: () {
              if (last case final v?) setHpf(v);
            },
            cancel: () {},
          );
        },
        onChanged: setHpf);
    final power = ConsoleKey(
        section: true,
        height: height,
        horizontalPadding: 0,
        label: 'HPF',
        glyph: const Icon(Icons.power_settings_new,
            size: AppDesign.iconSize),
        toggle: true,
        on: eq.hpfOn,
        onColor: color,
        unavailableReason: 'High-pass switch is read only',
        onPressed: store.supports('hpf_on')
            ? () {
                if (bypass == store.inputStageContext('hpf_on')) {
                  store.setEqBandOn(0, !eq.hpfOn);
                }
              }
            : null);
    // The switch closes the row, one key wide.
    Widget switched(Widget first) => SizedBox(
        height: height,
        child: Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Expanded(child: first),
              ColoredBox(
                  color: ConsolePalette.of(context).line,
                  child: const SizedBox(width: 1)),
              SizedBox(width: AppDesign.touchTarget, child: power),
            ]));
    if (alone) return [switched(tile)];
    // Beside the bands the row is too narrow for both.
    return [
      switched(_header('HPF', color, on: eq.hpfOn)),
      // Line the frequency up with that of the bands.
      if (_shapeRows > 0) _noShapes(_shapeRows),
      tile,
    ];
  }

  /// Band selector for compositions too narrow for one panel per band.
  Widget _selector(ChannelEqVm eq, bool hasHpf) {
    final p = ConsolePalette.of(context);
    Widget cell(int band, String text) {
      final selected = eq.selectedBand == band;
      final color = p.bandColor(band);
      return Expanded(
          child: Semantics(
              button: true,
              selected: selected,
              label: band == 0 ? 'EQ HPF' : 'EQ Band $band',
              excludeSemantics: true,
              onTap: () => _pick(band),
              child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onTap: () => _pick(band),
                  child: Container(
                      alignment: Alignment.center,
                      color: selected ? color : null,
                      child: ConsoleShrink(child: Text(text,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: consoleTextStyle(
                              context, ConsoleTextRole.controlLabel,
                              weight: FontWeight.w600)
                              .copyWith(
                                  color: selected
                                      ? p.inkOn(color)
                                      : p.mutedText)))))));
    }

    return ConsoleSectionRow(children: [
      if (hasHpf) cell(0, 'HPF'),
      for (final band in eq.bands) cell(band.band, '${band.band}'),
    ]);
  }

  // --- plot card -----------------------------------------------------------

  Widget _power(ChannelStore store) {
    final bypass = store.linkedEditContext('eq_on');
    return ConsoleKey(
        section: true,
        label: 'EQ',
        semanticLabel: 'EQ',
        toggle: true,
        on: _eq.on,
        tone: ConsoleKeyTone.accent,
        onPressed: store.supports('eq_on') && store.paramBool('eq_on') != null
            ? () {
                if (bypass == store.linkedEditContext('eq_on') &&
                    store.eq.on == store.paramBool('eq_on')) {
                  store.setEqOn(!store.eq.on);
                }
              }
            : null);
  }

  Object? _bypassTarget;
  Object? _bypass;
  int _bypassChanges = 0;

  /// Counts the changes of the EQ switch, which end a touch of the graph.
  /// Values that arrive while the page loads or are missing for a moment do
  /// not end it.
  int _knownBypass(Object target, Object? current) {
    if (target != _bypassTarget) {
      _bypassTarget = target;
      _bypass = null;
    }
    if (current != null && current != _bypass) {
      if (_bypass != null) _bypassChanges++;
      _bypass = current;
    }
    return _bypassChanges;
  }

  Widget _plot(ChannelStore store, ChannelEqVm eq) {
    final hpf = store.inputStageContext('hpf_freq');
    final target =
        (store.connectionEpoch, store.controlAccessEpoch, store.stripKey);
    final bypass = _knownBypass(target, store.linkedEditContext('eq_on'));
    // The analyzer moves many times a second. The curve moves with the EQ.
    final response = eqResponseDb(eq);
    final hpfGrid = ParameterGrid.fromMetadata(store.paramMetadata('hpf_freq'));
    return ListenableBuilder(
                          listenable: Listenable.merge([
                            store.spectrum,
                            store.audioSpectrum,
                            store.audioSpectrumPeaks,
                          ]),
                          builder: (context, _) {
                            final bins = store.spectrum.value;
                            final frame = store.audioSpectrum.value;
                            final matches = store.spectrumMatchesEq;
                            final source =
                                _showRta ? store.spectrumSource(this) : null;
                            final pinned = source?.pinned != null;
                            return U4EqGraph(
                              key: ValueKey((target, bypass)),
                              sourceBadge: frame != null &&
                                      !frame.isShared &&
                                      (!matches ||
                                          pinned &&
                                              frame.feedbackCandidateBin ==
                                                  null)
                                  ? _RtaBadge(
                                      frame: frame,
                                      pinned: pinned,
                                      name: frame.ch != null &&
                                              source?.actual == frame.ch
                                          ? store
                                              .captureNameTarget(frame.ch)
                                              ?.name
                                          : null,
                                    )
                                  : null,
                              showFeedbackHint: matches,
                              beginEqGesture: store.beginEqGesture,
                              feedbackEq: store.canTargetSpectrum &&
                                      store.spectrumSelection == null
                                  ? null
                                  : store.feedbackEq,
                              hpfContext: hpf,
                              hpfGrid: hpfGrid,
                              height: 180,
                              framed: false,
                              eq: eq,
                              responseDb: response,
                              rtaBins: bins,
                              audioSpectrum: frame,
                              spectrograph: _view == _RtaView.spectrograph
                                  ? _history
                                  : null,
                              audioSpectrumPeaks:
                                  store.audioSpectrumPeaks.value,
                              rtaFloorDb:
                                  -(_rangeDb + _displayGain).toDouble(),
                              rtaCeilingDb: -_displayGain.toDouble(),
                              rtaActive: _showRta &&
                                  (frame != null || bins.isNotEmpty),
                              onSelectBand: _pick,
                              onResetGain: (band) {
                                store.setEqParam(band, 'g', 0);
                                widget.onFocus(_eqGainFocus(store, band));
                              },
                              onNode: (band, f, g) {
                                if (band == 0) {
                                  if (hpf !=
                                      store.inputStageContext('hpf_freq')) {
                                    return;
                                  }
                                  store.setEqParam(0, 'f', f);
                                } else {
                                  store.setEqParam(band, 'f', f);
                                  store.setEqParam(band, 'g', g);
                                }
                                widget.onFocus(eqFreqFocus(store, band));
                              },
                              onQ: (band, q) {
                                store.setEqParam(band, 'q', q);
                                widget.onFocus(_eqQFocus(store, band));
                              },
                            );
                          });
  }

  @override
  Widget build(BuildContext context) {
    _panels.clear();
    return ListenableBuilder(
        listenable: widget.store.eqChanges,
        builder: (context, _) => _content(context));
  }

  // The EQ as this build read it, so its parts do not each collect it again.
  late ChannelEqVm _eq;

  // Panels built since the last full build. A drag rebuilds the moved band.
  final _panels = <int, (int, Widget)>{};
  Widget _panel(int band, List<Widget> Function() build) {
    final revision = widget.store.eqBandRevision(band);
    final kept = _panels[band];
    if (kept != null && kept.$1 == revision) return kept.$2;
    final panel = _bandPanel(band, build());
    _panels[band] = (revision, panel);
    return panel;
  }

  Widget _content(BuildContext context) {
    final store = widget.store;
    final eq = _eq = store.eq;
    final wide = MediaQuery.sizeOf(context).width >= AppDesign.phoneBreakpoint;
    final hasHpf = store.paramApplies('hpf_on');
    final selected =
        eq.bands.where((b) => b.band == eq.selectedBand).firstOrNull ??
            eq.bands.firstOrNull;
    // A panel needs room for three shape keys at the minimum target size.
    const minPanelWidth = AppDesign.touchTarget * 3 +
        AppDesign.spaceSm * 2 +
        AppDesign.spaceMd * 2;
    Widget onButton(String leaf, String semanticsLabel) => _PowerKey(
        label: semanticsLabel,
        on: store.paramBool(leaf) == true,
        onTap: store.supports(leaf)
            ? () => store.cmdParam(leaf, store.paramBool(leaf) != true)
            : null);
    final filters = [
            if (store.paramApplies('hpf_slope') &&
                parameterChoices(store.paramMetadata('hpf_slope')).isNotEmpty)
              _ParameterChoices(
                      store: store,
                      leaf: 'hpf_slope',
                      label: 'Low cut slope',
                      fallback: '–',
                      onChanged: (value) =>
                          store.cmdParam('hpf_slope', value)),
            if (store.paramApplies('provider:hcf_on')) ...[
              _InputPreampControl(
                  headed: false,
                  store: store,
                  leaf: 'provider:hcf_freq',
                  label: 'High cut',
                  section: 'Input filters',
                  onFocus: widget.onFocus,
                  trailing: onButton('provider:hcf_on', 'High cut')),
              _ParameterChoices(
                  store: store,
                  leaf: 'provider:hcf_slope',
                  label: 'High cut slope',
                  fallback: '–',
                  onChanged: (value) =>
                      store.cmdParam('provider:hcf_slope', value)),
            ],
            if (store.paramApplies('provider:filter_model')) ...[
              Row(children: [
                Expanded(
                    child: _ParameterChoices(
                        store: store,
                        leaf: 'provider:filter_model',
                        label: 'Tool filter',
                        fallback: '–',
                        onChanged: (value) =>
                            store.cmdParam('provider:filter_model', value))),
                const SizedBox(width: AppDesign.spaceSm),
                onButton('provider:filter_on', 'Tool filter'),
              ]),
              for (final control in const [
                ('provider:filter_tilt', 'Tilt'),
                ('provider:filter_low', 'Low contour'),
                ('provider:filter_high', 'High process'),
                ('provider:filter_ap1_freq', 'Frequency'),
                ('provider:filter_ap2_freq', 'Frequency'),
                ('provider:filter_ap2_q', 'Q'),
              ])
                if (store.paramMetadata(control.$1)?['hidden'] != true)
                  _InputPreampControl(
                          headed: false,
                          store: store,
                          leaf: control.$1,
                          label: control.$2,
                          section: 'Tool filter',
                          onFocus: widget.onFocus),
            ],
    ];
    final filterSection = Padding(
        padding: AppDesign.panelPadding,
        child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: AppDesign.spaceSm,
            children: filters));
    if (AppDesign.landscapePhone(MediaQuery.sizeOf(context))) {
      return _ProcessorFrame(
          store: store,
          power: _power(store),
          presets: ProcessorPresetKind.eq,
          end: ListenableBuilder(
              listenable:
                  Listenable.merge([store.spectrum, store.audioSpectrum]),
              builder: (context, _) => _analyzerMenu(context)),
          note: eq.responseNote,
          dimmed: !eq.on,
          graph: _plot(store, eq),
          keys: _sidewaysKeys(selected, hasHpf),
          rows: ConsoleSectionRow.heightOf(context) +
              _EqValueTile.heightOf(context) +
              2,
          sections: _sidewaysRows(selected, hasHpf),
          below: filters.isEmpty
              ? null
              : ConsoleSections(children: [filterSection]));
    }
    return LayoutBuilder(builder: (context, bounds) {
      final panels = eq.bands.length + (hasHpf ? 1 : 0);
      final gaps = AppDesign.spaceSm * (panels - 1);
      final row = wide &&
          panels > 0 &&
          (bounds.maxWidth - gaps) / panels >= minPanelWidth;
      return _ProcessorFrame(
          store: store,
          power: _power(store),
          presets: ProcessorPresetKind.eq,
          end: ListenableBuilder(
              listenable:
                  Listenable.merge([store.spectrum, store.audioSpectrum]),
              builder: (context, _) => _analyzerMenu(context)),
          note: eq.responseNote,
          dimmed: !eq.on,
          graph: _plot(store, eq),
          sections: [
            if (!row) ...[
              _selector(eq, hasHpf),
              if (eq.selectedBand == 0 && hasHpf)
                ..._hpfSections(alone: true)
              else if (selected != null)
                ..._bandSections(selected, alone: true),
              if (filters.isNotEmpty) filterSection,
            ],
          ],
          below: !row
              ? null
              : Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  spacing: AppDesign.spaceSm,
                  children: [
              IntrinsicHeight(
                  child: Row(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      spacing: AppDesign.spaceSm,
                      children: [
                    if (hasHpf)
                      Expanded(
                          flex: 3,
                          child: _panel(0, () => _hpfSections(alone: false))),
                    for (final band in eq.bands)
                      Expanded(
                          flex: 4,
                          child: _panel(band.band,
                              () => _bandSections(band, alone: false))),
                  ])),
              if (filters.isNotEmpty)
                ConsoleSections(children: [filterSection]),
          ]));
    });
  }
}

class _RtaSettings extends StatelessWidget {
  final ChannelStore store;
  const _RtaSettings({required this.store});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final epoch = store.connectionEpoch;
    final accessEpoch = store.controlAccessEpoch;
    final key = store.stripKey;
    bool current(DestinationControlVm row) =>
        context.mounted &&
        store.connectionEpoch == epoch &&
        store.controlAccessEpoch == accessEpoch &&
        store.stripKey == key &&
        row.authority == 'verified' &&
        store.destinationControlIsCurrent(row);
    return ConsoleActionGroup(children: [
      for (final row in store.rtaSettings)
        if (row.choices.isNotEmpty)
          PopupMenuButton<double>(
            popUpAnimationStyle: AnimationStyle.noAnimation,
            enabled: current(row),
            initialValue: row.value,
            tooltip: 'Shared RTA ${row.label}',
            color: palette.processingPanel,
            onSelected: (value) {
              if (current(row) &&
                  value != row.value &&
                  row.allowsValue(value)) {
                store.setDestinationControl(row, value);
              }
            },
            itemBuilder: (_) => [
              for (final choice in row.choices)
                PopupMenuItem(value: choice.value, child: Text(choice.label)),
            ],
            child: _ProcessingButton(
                label: '${row.label}  ${row.valueLabel ?? '–'}',
                enabled: current(row)),
          )
        else if (row.numeric)
          _ProcessingButton(
            label: '${row.label}  ${row.valueLabel ?? '–'}',
            onTap: !current(row)
                ? null
                : () async {
                    var value = row.value!;
                    final selected = await showConsoleDialog<double>(
                      context,
                      builder: (dialogContext) => StatefulBuilder(
                          builder: (dialogContext, setState) =>
                              ConsoleDialog(
                                title: 'Shared RTA ${row.label}',
                                scrollable: false,
                                content: Slider(
                                  value: value.clamp(row.min!, row.max!),
                                  min: row.min!,
                                  max: row.max!,
                                  label: value.toStringAsFixed(row.decimals),
                                  onChanged: (next) =>
                                      setState(() => value = next),
                                ),
                                actions: [
                                  ConsoleButton(
                                      variant: ConsoleButtonVariant.quiet,
                                      size: ConsoleButtonSize.regular,
                                      onPressed: () =>
                                          Navigator.pop(dialogContext),
                                      label: 'Cancel'),
                                  ConsoleButton(
                                      variant: ConsoleButtonVariant.primary,
                                      size: ConsoleButtonSize.regular,
                                      onPressed: () =>
                                          Navigator.pop(dialogContext, value),
                                      label: 'Apply'),
                                ],
                              )),
                    );
                    if (selected != null &&
                        current(row) &&
                        row.allowsValue(selected)) {
                      await store.setDestinationControl(row, selected);
                    }
                  },
          ),
    ]);
  }
}
