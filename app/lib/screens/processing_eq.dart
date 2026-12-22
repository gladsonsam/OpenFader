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
    final label = !_showRta
        ? 'RTA off'
        : !active
            ? 'RTA idle'
            : frame?.isShared == true || store.spectrumNotice != null
                ? 'Shared'
                : selection?.position ?? 'RTA';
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
                    child: const Row(children: [
                      Icon(Icons.refresh, size: 18),
                      SizedBox(width: 8),
                      Text('Resume RTA'),
                    ])),
                const PopupMenuDivider(),
              ],
              if (source != null)
                PopupMenuItem(
                  value: source,
                  child: const Row(children: [
                    Icon(Icons.push_pin_outlined, size: 18),
                    SizedBox(width: 8),
                    Text('Source'),
                  ]),
                ),
              const PopupMenuItem(
                  value: _RtaView.overlay, child: Text('Spectrum')),
              if (display)
                const PopupMenuItem(
                    value: _RtaView.spectrograph, child: Text('Spectrograph')),
              const PopupMenuItem(value: _RtaView.off, child: Text('Off')),
              if (_showRta && selection != null) ...[
                const PopupMenuDivider(),
                for (final position in selection.choices)
                  CheckedPopupMenuItem(
                      checked: position == selection.position,
                      value: (receipt: selection, position: position),
                      child: Text(position)),
              ] else if (_showRta && !active && store.spectrumNotice != null)
                PopupMenuItem(
                    enabled: false, child: Text(store.spectrumNotice!)),
              if (display || store.rtaSettings.isNotEmpty) ...[
                const PopupMenuDivider(),
                const PopupMenuItem(
                    value: _RtaView.settings, child: Text('Settings')),
              ],
            ],
        child: Container(
            constraints: const BoxConstraints(minHeight: AppDesign.touchTarget),
            padding: const EdgeInsets.symmetric(horizontal: 8),
            decoration: BoxDecoration(
                color: active ? palette.processingSelected : palette.chip,
                borderRadius: AppDesign.radius),
            child: Row(mainAxisSize: MainAxisSize.min, children: [
              Icon(
                  _view == _RtaView.spectrograph
                      ? Icons.gradient
                      : Icons.graphic_eq,
                  color: active ? palette.accent : palette.mutedText,
                  size: 19),
              const SizedBox(width: 5),
              Text(label, style: consoleTextStyle(context, ConsoleTextRole.body)),
              Icon(Icons.arrow_drop_down, color: palette.mutedText, size: 18),
            ])));
  }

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
        unavailableReason: 'Not available on this mixer',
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
        unavailableReason: 'Not available on this mixer',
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
            : 'Not available on this mixer',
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

  Widget _shapeKeys(EqBandVm band, Color color, {required bool large}) {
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
          expand: true,
          label: choice.label,
          semanticLabel: 'Band ${band.band} ${choice.label}',
          toggle: true,
          on: value == choice.value,
          onColor: color,
          size: large ? ConsoleKeySize.regular : ConsoleKeySize.compact,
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

    final perRow = math.min(3, band.typeChoices.length);
    final rows = <Widget>[];
    for (var i = 0; i < band.typeChoices.length; i += perRow) {
      final slice = band.typeChoices.skip(i).take(perRow).toList();
      rows.add(Row(children: [
        for (var k = 0; k < perRow; k++) ...[
          if (k > 0) const SizedBox(width: AppDesign.spaceSm),
          Expanded(child: k < slice.length ? key(slice[k]) : const SizedBox()),
        ],
      ]));
    }
    return Column(mainAxisSize: MainAxisSize.min, children: rows);
  }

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
        child: Text(title,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: consoleTextStyle(context, ConsoleTextRole.sectionTitle,
                weight: FontWeight.w700)
                .copyWith(color: on ? p.inkOn(color) : p.text)));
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

  Widget _panelFrame(
      {required int band, required Widget header, required Widget body}) {
    final p = ConsolePalette.of(context);
    final selected = _eq.selectedBand == band;
    return DecoratedBox(
        position: DecorationPosition.foreground,
        decoration: BoxDecoration(
            borderRadius: AppDesign.radius,
            border: selected
                ? Border.all(color: p.accent, width: 2)
                : null),
        child: DecoratedBox(
            decoration: BoxDecoration(
                color: p.panel,
                borderRadius: AppDesign.radius,
                border: Border.all(color: p.linePanel)),
            child: ClipRRect(
                borderRadius: AppDesign.radius,
                child: Column(
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      header,
                      Padding(padding: AppDesign.panelPadding, child: body),
                    ]))));
  }

  Widget _bandPanel(EqBandVm band, {required bool reserveShapes}) {
    final p = ConsolePalette.of(context);
    final color = p.bandColor(band.band);
    final large = ConsoleDensity.of(context).largeTargets;
    final leaf = 'eq${band.band}_on';
    // Unsupported native bypass is not an action on this provider.
    final editable =
        widget.store.paramBool(leaf) != null && widget.store.supports(leaf);
    return _panelFrame(
        band: band.band,
        header: _header('Band ${band.band}', color,
            on: band.on,
            semanticsLabel:
                'Band ${band.band} ${band.on ? 'on, bypass' : 'bypassed, enable'}',
            onTap: editable
                ? () => widget.store.setEqBandOn(band.band, !band.on)
                : null),
        body: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (band.typeChoices.isNotEmpty)
                _shapeKeys(band, color, large: large)
              else if (reserveShapes)
                const SizedBox(height: AppDesign.touchTarget),
              const SizedBox(height: AppDesign.spaceSm),
              _freqTile(band, color),
              const SizedBox(height: AppDesign.spaceSm),
              _gainTile(band, color),
              const SizedBox(height: AppDesign.spaceSm),
              _qTile(band, color),
            ]));
  }

  Widget _hpfPanel() {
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

    return _panelFrame(
        band: 0,
        header: _header('HPF', color),
        body: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              // Line the frequency tile up with the band panels' tiles.
              if (eq.bands.any((b) => b.typeChoices.isNotEmpty)) ...[
                const SizedBox(height: AppDesign.touchTarget),
                const SizedBox(height: AppDesign.spaceSm),
              ],
              _EqValueTile(
                  icon: const Icon(Icons.swap_horiz),
                  label: 'HPF frequency',
                  text: _hz(eq.hpfF),
                  unit: _hzUnit(eq.hpfF),
                  value: eq.hpfF,
                  min: range?.first ?? 0,
                  max: range?.last ?? 1,
                  color: color,
                  enabled: range != null,
                  unavailableReason: 'Not available on this mixer',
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
                  onChanged: setHpf),
              const SizedBox(height: AppDesign.spaceSm),
              ConsoleKey(
          expand: true,
                  label: 'On',
                  semanticLabel: 'HPF',
                  toggle: true,
                  on: eq.hpfOn,
                  onColor: color,
                  size: ConsoleDensity.of(context).largeTargets
                      ? ConsoleKeySize.regular
                      : ConsoleKeySize.compact,
                  unavailableReason: 'High-pass switch is read only',
                  onPressed: store.supports('hpf_on')
                      ? () {
                          if (bypass == store.inputStageContext('hpf_on')) {
                            store.setEqBandOn(0, !eq.hpfOn);
                          }
                        }
                      : null),
            ]));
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
                      constraints: const BoxConstraints(
                          minHeight: AppDesign.touchTarget),
                      alignment: Alignment.center,
                      decoration: BoxDecoration(
                          color: selected ? color : null,
                          borderRadius: AppDesign.radius),
                      child: Text(text,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: consoleTextStyle(
                              context, ConsoleTextRole.controlLabel,
                              weight: FontWeight.w600)
                              .copyWith(
                                  color: selected
                                      ? p.inkOn(color)
                                      : p.mutedText))))));
    }

    return Container(
        padding: const EdgeInsets.all(AppDesign.spaceXs),
        decoration: BoxDecoration(
            color: p.chip, borderRadius: AppDesign.radius),
        child: Row(children: [
          if (hasHpf) cell(0, 'HPF'),
          for (final band in eq.bands) cell(band.band, '${band.band}'),
        ]));
  }

  // --- plot card -----------------------------------------------------------

  Widget _footer(ChannelStore store, bool large) {
    final bypass = store.linkedEditContext('eq_on');
    final size = large ? ConsoleKeySize.regular : ConsoleKeySize.compact;
    return Container(
        padding: const EdgeInsets.symmetric(
            horizontal: AppDesign.spaceMd, vertical: AppDesign.spaceXs),
        decoration: BoxDecoration(
            border: Border(
                top: BorderSide(color: ConsolePalette.of(context).linePanel))),
        child: LayoutBuilder(builder: (context, bounds) {
          final unit = (bounds.maxWidth - AppDesign.spaceSm) / 8;
          // The word needs its full width beside the analyzer choice.
          final short = unit * 3 < AppDesign.touchTarget * 3;
          return Row(children: [
          SizedBox(
              width: math.min(AppDesign.touchTarget * 2, unit * 2),
              child: ConsoleKey(
          expand: true,
                  label: 'EQ',
                  semanticLabel: 'EQ',
                  toggle: true,
                  on: _eq.on,
                  tone: ConsoleKeyTone.accent,
                  size: size,
                  onPressed: store.supports('eq_on') &&
                          store.paramBool('eq_on') != null
                      ? () {
                          if (bypass == store.linkedEditContext('eq_on') &&
                              store.eq.on == store.paramBool('eq_on')) {
                            store.setEqOn(!store.eq.on);
                          }
                        }
                      : null)),
          const SizedBox(width: AppDesign.spaceSm),
          SizedBox(
              width: short ? AppDesign.touchTarget : AppDesign.touchTarget * 3,
              child: ConsoleKey(
          expand: true,
                  label: 'Presets',
                  size: size,
                  glyph: short
                      ? const Icon(Icons.folder_outlined,
                          size: AppDesign.iconSize)
                      : const Row(mainAxisSize: MainAxisSize.min, children: [
                    Flexible(
                        child: Text('Presets',
                            maxLines: 1, overflow: TextOverflow.ellipsis)),
                    Icon(Icons.arrow_drop_down,
                        size: AppDesign.iconSize),
                  ]),
                  onPressed: () {
                    final target =
                        store.capturePresetTarget(ProcessorPresetKind.eq);
                    showProcessorPresetLibrary(
                        context, store, ProcessorPresetKind.eq, target);
                  })),
          const Spacer(),
          ListenableBuilder(
              listenable:
                  Listenable.merge([store.spectrum, store.audioSpectrum]),
              builder: (context, _) => _analyzerMenu(context)),
        ]);
        }));
  }

  Widget _plot(ChannelStore store, ChannelEqVm eq, bool large) {
    final p = ConsolePalette.of(context);
    final hpf = store.inputStageContext('hpf_freq');
    final target =
        (store.connectionEpoch, store.controlAccessEpoch, store.stripKey);
    final bypass = store.linkedEditContext('eq_on');
    return Opacity(
        opacity: eq.on || p.isLight ? 1 : .55,
        child: DecoratedBox(
            decoration: BoxDecoration(
                color: p.panel,
                borderRadius: AppDesign.radius,
                border: Border.all(color: p.linePanel)),
            child: ClipRRect(
                borderRadius: AppDesign.radius,
                child: Column(children: [
                  Expanded(
                      child: ListenableBuilder(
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
                              hpfGrid: ParameterGrid.fromMetadata(
                                  store.paramMetadata('hpf_freq')),
                              height: 180,
                              framed: false,
                              eq: eq,
                              responseDb: eqResponseDb(eq),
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
                          })),
                  _footer(store, large),
                ]))));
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
  final _panels = <(int, bool), (int, Widget)>{};
  Widget _panel(int band, bool reserveShapes, Widget Function() build) {
    final revision = widget.store.eqBandRevision(band);
    final kept = _panels[(band, reserveShapes)];
    if (kept != null && kept.$1 == revision) return kept.$2;
    final panel = build();
    _panels[(band, reserveShapes)] = (revision, panel);
    return panel;
  }

  Widget _content(BuildContext context) {
    final store = widget.store;
    final eq = _eq = store.eq;
    final wide = MediaQuery.sizeOf(context).width >= AppDesign.phoneBreakpoint;
    final large = ConsoleDensity.of(context).largeTargets;
    final hasHpf = store.paramApplies('hpf_on');
    final selected =
        eq.bands.where((b) => b.band == eq.selectedBand).firstOrNull ??
            eq.bands.firstOrNull;
    final reserveShapes = eq.bands.any((b) => b.typeChoices.isNotEmpty);
    // A panel needs room for three shape keys at the minimum target size.
    const minPanelWidth = AppDesign.touchTarget * 3 +
        AppDesign.spaceSm * 2 +
        AppDesign.spaceMd * 2;
    Widget onButton(String leaf, String semanticsLabel) => _ProcessingButton(
        label: 'On',
        active: store.paramBool(leaf) == true,
        semanticsLabel: semanticsLabel,
        onTap: store.supports(leaf)
            ? () => store.cmdParam(leaf, store.paramBool(leaf) != true)
            : null);
    return LayoutBuilder(builder: (context, bounds) {
      final scale = bounds.maxWidth / 1443;
      final panels = eq.bands.length + (hasHpf ? 1 : 0);
      final gaps = AppDesign.spaceSm * (panels - 1);
      final row = wide &&
          panels > 0 &&
          (bounds.maxWidth - gaps) / panels >= minPanelWidth;
      const footerHeight = AppDesign.touchTarget + AppDesign.spaceSm + 1;
      return ProcessingLayout(
          preferredGraphHeight: (wide ? 665 * scale : bounds.maxWidth) +
              footerHeight,
          header: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if (_showRta && store.rtaSettings.isNotEmpty) ...[
                  _RtaSettings(store: store),
                  const SizedBox(height: AppDesign.spaceSm),
                ],
                if (eq.responseNote != null)
                  Padding(
                      padding:
                          const EdgeInsets.only(bottom: AppDesign.spaceSm),
                      child: Text(eq.responseNote!,
                          style: consoleTextStyle(
                              context, ConsoleTextRole.body,
                              tone: ConsoleTextTone.muted))),
              ]),
          graph: _plot(store, eq, large),
          controls:
              Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
            const SizedBox(height: AppDesign.spaceSm),
            if (row)
              IntrinsicHeight(
                  child: Row(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                    if (hasHpf) ...[
                      Expanded(
                          flex: 3, child: _panel(0, false, _hpfPanel)),
                      const SizedBox(width: AppDesign.spaceSm),
                    ],
                    for (var i = 0; i < eq.bands.length; i++) ...[
                      if (i > 0) const SizedBox(width: AppDesign.spaceSm),
                      Expanded(
                          flex: 4,
                          child: _panel(
                              eq.bands[i].band,
                              reserveShapes,
                              () => _bandPanel(eq.bands[i],
                                  reserveShapes: reserveShapes))),
                    ],
                  ]))
            else ...[
              _selector(eq, hasHpf),
              const SizedBox(height: AppDesign.spaceSm),
              if (eq.selectedBand == 0 && hasHpf)
                _hpfPanel()
              else if (selected != null)
                _bandPanel(selected, reserveShapes: false),
            ],
            const SizedBox(height: AppDesign.spaceSm),
            if (store.paramApplies('hpf_slope') &&
                parameterChoices(store.paramMetadata('hpf_slope')).isNotEmpty)
              Padding(
                  padding: const EdgeInsets.only(top: 7),
                  child: _ParameterChoices(
                      store: store,
                      leaf: 'hpf_slope',
                      label: 'Low cut slope',
                      fallback: 'Loading…',
                      compact: true,
                      onChanged: (value) =>
                          store.cmdParam('hpf_slope', value))),
            if (store.paramApplies('provider:hcf_on')) ...[
              const SizedBox(height: 14),
              _InputPreampControl(
                  store: store,
                  leaf: 'provider:hcf_freq',
                  label: 'High cut',
                  section: 'Input filters',
                  onFocus: widget.onFocus,
                  trailing: onButton('provider:hcf_on', 'High cut enabled')),
              const SizedBox(height: 7),
              _ParameterChoices(
                  store: store,
                  leaf: 'provider:hcf_slope',
                  label: 'High cut slope',
                  fallback: 'Loading…',
                  compact: true,
                  onChanged: (value) =>
                      store.cmdParam('provider:hcf_slope', value)),
            ],
            if (store.paramApplies('provider:filter_model')) ...[
              const SizedBox(height: 14),
              Row(children: [
                Expanded(
                    child: _ParameterChoices(
                        store: store,
                        leaf: 'provider:filter_model',
                        label: 'Tool filter',
                        fallback: 'Loading…',
                        compact: true,
                        onChanged: (value) =>
                            store.cmdParam('provider:filter_model', value))),
                const SizedBox(width: 8),
                onButton('provider:filter_on', 'Tool filter enabled'),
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
                  Padding(
                      padding: const EdgeInsets.only(top: 7),
                      child: _InputPreampControl(
                          store: store,
                          leaf: control.$1,
                          label: control.$2,
                          section: 'Tool filter',
                          onFocus: widget.onFocus)),
            ],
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
