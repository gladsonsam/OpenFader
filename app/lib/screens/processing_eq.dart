part of 'channel.dart';

enum _RtaView { overlay, spectrograph, off, settings }

typedef _RtaChoice = ({SpectrumSelection receipt, String position});

class _EqTab extends StatefulWidget {
  final ChannelStore store;
  final ValueChanged<ChannelFocus> onFocus;
  final List<ConsoleMoreAction> more;
  const _EqTab({
    required this.store,
    required this.onFocus,
    this.more = const [],
  });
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
              _MenuChoice<int>(
                label: label,
                value: show?.call(current) ?? '$current dB',
                current: current,
                options: [
                  for (final v in values) (v, show?.call(v) ?? '$v dB'),
                ],
                onChanged: (value) {
                  if (!active() || !dialog.mounted || !context.mounted) return;
                  setState(() => change(value));
                  refresh(() {});
                },
              );
          return ConsoleGroup(title: 'Display', children: [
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
              : 'Analyzer'
        : null;
    final label = kept ?? (!_showRta
        ? 'Analyzer off'
        : !active
            ? resume != null
                ? 'Analyzer paused'
                : 'Analyzer idle'
            : frame?.isShared == true || store.spectrumNotice != null
                ? 'Analyzer shared'
                : selection == null
                    ? 'Analyzer'
                    : 'Analyzer ${selection.position.replaceFirst(' EQ', '')}');
    if (active) _lastLive = (epoch, label);
    return PopupMenuButton<Object>(
        key: ValueKey((epoch, access, key)),
        popUpAnimationStyle: AnimationStyle.noAnimation,
        color: palette.processingPanel,
        tooltip: '',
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
                    ? SizedBox(
                        width: AppDesign.dialogMaxWidth,
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          mainAxisSize: MainAxisSize.min,
                          spacing: AppDesign.spaceMd,
                          children: [
                            if (display) _displayControls(dialog, current),
                            if (store.rtaSettings.isNotEmpty)
                              _RtaSettings(store: store),
                          ],
                        ),
                      )
                    : const ConsoleText('Analyzer unavailable',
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
                    child: _rtaRow('Resume analyzer', Icons.refresh)),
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
        child: LayoutBuilder(builder: (context, _) {
          final short = MediaQuery.sizeOf(context).width < AppDesign.phoneBreakpoint;
          final icon = Icon(
              _view == _RtaView.spectrograph
                  ? Icons.gradient
                  : Icons.graphic_eq,
              color: active || kept != null ? palette.accent : palette.mutedText,
              size: AppDesign.iconSize);
          return SizedBox(
              width: AppDesign.touchTarget * (short ? 1 : 3),
              height: AppDesign.touchTarget,
              child: short
                  ? icon
                  : Row(mainAxisAlignment: MainAxisAlignment.center, children: [
                      icon,
                      const SizedBox(width: AppDesign.spaceXs),
                      Flexible(
                          child: ConsoleFitText([label],
                              style: consoleTextStyle(
                                  context, ConsoleTextRole.smallLabel))),
                      Icon(Icons.arrow_drop_down,
                          color: palette.mutedText, size: 18),
                    ]));
        }));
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
      EqBandVm? Function(EqGesture, double) move) {
    final motion = widget.store.beginEqGesture(band);
    if (motion == null) return null;
    return (
      move: (v) => move(motion, v) != null,
      finish: motion.finish,
      cancel: () => motion.finish(cancel: true),
    );
  }

  Widget _freqTile(EqBandVm band, Color color) {
    final leaf = 'eq${band.band}_f';
    final captured = widget.store.linkedEditContext(leaf);
    final range = band.fRange;
    return _EqValueTile(
        // A drag stays with the band it began on.
        key: ValueKey(leaf),
        name: 'Frequency',
        inline: _sideways,
        label: 'Band ${band.band} frequency',
        text: _hz(band.f),
        unit: _hzUnit(band.f),
        spoken: (v) => '${_hz(v)} ${_hzUnit(v)}',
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
            band, (motion, v) => motion.move(f: v)),
        onChanged: (v) {
          if (captured != widget.store.linkedEditContext(leaf)) return;
          widget.store.setEqParam(band.band, 'f', v);
        });
  }

  Widget _gainTile(EqBandVm band, Color color) {
    final leaf = 'eq${band.band}_g';
    final captured = widget.store.linkedEditContext(leaf);
    final range = band.gRange;
    final min = range?.first ?? 0;
    final max = range?.last ?? 1;
    return _EqValueTile(
        // A drag stays with the band it began on.
        key: ValueKey(leaf),
        name: 'Gain',
        inline: _sideways,
        label: 'Band ${band.band} gain',
        text: _signed(band.g),
        unit: 'dB',
        spoken: (v) => '${_signed(v)} dB',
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
            band, (motion, v) => motion.move(g: v)),
        onChanged: (v) {
          if (captured != widget.store.linkedEditContext(leaf)) return;
          widget.store.setEqParam(band.band, 'g', v);
        });
  }

  Widget _qTile(EqBandVm band, Color color) {
    final leaf = 'eq${band.band}_q';
    final captured = widget.store.linkedEditContext(leaf);
    final range = band.qRange;
    final nativeDefault =
        widget.store.paramMetadata('eq${band.band}_q')?['default'];
    return _EqValueTile(
        // A drag stays with the band it began on.
        key: ValueKey(leaf),
        name: 'Width',
        inline: _sideways,
        label: 'Band ${band.band} Q',
        text: 'Q ${band.q.toStringAsFixed(1)}',
        unit: '',
        spoken: (v) => 'Q ${v.toStringAsFixed(1)}',
        // A high Q is narrow.
        reversed: true,
        value: band.q,
        min: range?.first ?? 0,
        max: range?.last ?? 1,
        color: color,
        enabled: range != null,
        unavailableReason: 'Not available now',
        resetValue: nativeDefault is num && nativeDefault.isFinite
            ? nativeDefault.toDouble()
            : null,
        onFocus: () {
          _pick(band.band);
          widget.onFocus(_eqQFocus(widget.store, band.band));
        },
        beginDrag: () => _bandDrag(
            band, (motion, v) => motion.move(q: v)),
        onChanged: (v) {
          if (captured != widget.store.linkedEditContext(leaf)) return;
          widget.store.setEqParam(band.band, 'q', v);
        });
  }

  // --- shape ---------------------------------------------------------------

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
          spacing: AppDesign.spaceSm,
          children: [
            if (glyph != null) EqShapeGlyph(glyph),
            Flexible(
                child: ConsoleShrink(child: Text(eqShapeName(choice.label),
                    maxLines: 1, overflow: TextOverflow.ellipsis))),
          ]);
    }

    return Builder(
        builder: (anchor) => ConsoleKey(
            expand: true,
            label: 'Shape',
            semanticLabel: 'Band ${band.band} shape, '
                '${shown == null ? '–' : eqShapeName(shown.label)}',
            unavailableReason: 'Shape is read only on this mixer',
            glyph: Row(spacing: AppDesign.spaceSm, children: [
              Expanded(child: shown == null ? const Text('–') : face(shown)),
              const ConsoleSelectArrow(),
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

  List<Widget> _tiles(EqBandVm band, Color color) => [
        for (final (range, leaf, tile) in [
          (band.fRange, 'f', _freqTile),
          (band.gRange, 'g', _gainTile),
          (band.qRange, 'q', _qTile),
        ])
          if ((range != null ||
                  widget.store.paramApplies('eq${band.band}_$leaf')) &&
              !(leaf == 'q' && _qUnused(band)))
            tile(band, color),
      ];

  // --- panels --------------------------------------------------------------

  /// The open band, or one beside the others.
  Widget _bandPanel(int band, List<Widget> children) => ConsoleSections(
          selected: _selectable && _eq.selectedBand == band,
          children: [
            Padding(
                padding: _sideways
                    ? const EdgeInsets.fromLTRB(AppDesign.spaceMd, 0,
                        AppDesign.spaceMd, AppDesign.spaceSm)
                    : AppDesign.panelPadding,
                child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: children)),
          ]);

  /// The number of a band as on the graph, its name and what is set for it.
  Widget _bandHead(int band, {bool on = true, List<Widget> keys = const []}) {
    final p = ConsolePalette.of(context);
    final color = p.bandColor(band);
    return SizedBox(
        height: math.max(AppDesign.touchTarget, ConsoleSectionRow.heightOf(context)),
        child: Row(spacing: AppDesign.spaceSm, children: [
          if (band > 0)
            ExcludeSemantics(
                child: Container(
                    width: AppDesign.spaceXl,
                    height: AppDesign.spaceXl,
                    alignment: Alignment.center,
                    decoration: BoxDecoration(
                        shape: BoxShape.circle,
                        color: on ? color : null,
                        border: Border.all(color: color, width: 2)),
                    child: ConsoleShrink(
                        child: Text('$band',
                            style: consoleTextStyle(
                                    context, ConsoleTextRole.smallLabel,
                                    weight: FontWeight.w700)
                                .copyWith(
                                    height: 1,
                                    color: on ? p.inkOn(color) : p.text))))),
          Expanded(
              child: ConsoleText(band == 0 ? 'Low cut' : 'Band $band',
                  role: ConsoleTextRole.sectionTitle, maxLines: 1,
                  overflow: TextOverflow.ellipsis)),
          ...keys,
        ]));
  }

  /// [alone] when the picker over it already names the band.
  List<Widget> _bandSections(EqBandVm band, {required bool alone}) {
    final color = ConsolePalette.of(context).bandColor(band.band);
    final leaf = 'eq${band.band}_on';
    // Unsupported native bypass is not an action on this provider.
    final editable =
        widget.store.paramBool(leaf) != null && widget.store.supports(leaf);
    final shape = band.typeChoices.isEmpty ? null : _shapeKey(band, color);
    final shapes = _eq.bands.any((band) => band.typeChoices.isNotEmpty);
    return [
      _bandHead(band.band, on: band.on, keys: [
        if (editable)
          _PowerKey(
              label: 'Band ${band.band}',
              on: band.on,
              onTap: () => widget.store.setEqBandOn(band.band, !band.on)),
        if (alone && !_sideways && shape != null)
          SizedBox(width: AppDesign.touchTarget * 3.25, child: shape),
      ]),
      // Beside the others or the graph there is no room for both on a line.
      if (alone ? _sideways && shape != null : shapes)
        SizedBox(height: AppDesign.controlHeight, child: shape),
      ..._tiles(band, color),
    ];
  }

  List<Widget> _hpfSections({required bool alone}) {
    final store = widget.store;
    final eq = _eq;
    final color = ConsolePalette.of(context).bandColor(0);
    final range = eq.hpfRange;
    final off = !store.paramApplies('hpf_on') && !eq.hpfOn;
    final bypass = store.inputStageContext('hpf_on');
    final frequency = store.inputStageContext('hpf_freq');
    void setHpf(double v) {
      if (frequency != store.inputStageContext('hpf_freq')) return;
      store.setEqParam(0, 'f', v);
      widget.onFocus(eqFreqFocus(store, 0));
    }

    return [
      _bandHead(0, on: eq.hpfOn, keys: [
        if (store.supports('hpf_on'))
          ConsoleSwitch(
              label: 'Low cut',
              value: eq.hpfOn,
              onChanged: (_) {
                if (bypass == store.inputStageContext('hpf_on')) {
                  store.setEqBandOn(0, !eq.hpfOn);
                }
              }),
      ]),
      // Line the frequency up with that of the bands.
      if (!alone && eq.bands.any((band) => band.typeChoices.isNotEmpty))
        const SizedBox(height: AppDesign.controlHeight),
      _EqValueTile(
          name: 'Frequency',
          inline: _sideways,
          label: 'Low cut frequency',
          // Without a switch it is off at its lowest.
          text: off ? 'Off' : _hz(eq.hpfF),
          unit: off ? '' : _hzUnit(eq.hpfF),
          spoken: (v) => '${_hz(v)} ${_hzUnit(v)}',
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
          onChanged: setHpf),
    ];
  }

  /// A key for each band, in the colors of the graph, with where it works.
  Widget _picker(ChannelEqVm eq, bool hasHpf) {
    final p = ConsolePalette.of(context);
    Widget cell(int band, String text, double frequency, bool on) {
      final selected = eq.selectedBand == band;
      final color = p.readable(p.bandColor(band));
      final label = band == 0 ? 'EQ low cut' : 'EQ Band $band';
      return Semantics(
          button: true,
          selected: selected,
          label: '$label, ${_hz(frequency)} ${_hzUnit(frequency)}'
              '${on ? '' : ', off'}',
          excludeSemantics: true,
          onTap: () => _pick(band),
          child: ConsoleFocus(onTap: () => _pick(band), child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTap: () => _pick(band),
              child: Container(
                  alignment: Alignment.center,
                  padding:
                      const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
                  decoration: BoxDecoration(
                      color: selected
                          ? Color.alphaBlend(
                              p.bandColor(band).withValues(alpha: .24), p.well)
                          : p.well,
                      borderRadius: AppDesign.actionCorners,
                      border: Border.all(
                          color: selected ? p.bandColor(band) : p.panelLine,
                          width: selected ? 2 : 1)),
                  child: Column(
                      mainAxisAlignment: MainAxisAlignment.center,
                      children: [
                        ConsoleShrink(
                            child: Text(text,
                                maxLines: 1,
                                style: consoleTextStyle(
                                        context, ConsoleTextRole.controlLabel,
                                        weight: FontWeight.w700)
                                    .copyWith(
                                        color: selected ? p.text : color))),
                        ConsoleShrink(
                            child: Text(
                                on ? _shortHz(frequency) : 'Off',
                                maxLines: 1,
                                style: consoleTextStyle(
                                    context, ConsoleTextRole.caption,
                                    tone: selected
                                        ? ConsoleTextTone.normal
                                        : ConsoleTextTone.muted))),
                      ]))),));
    }

    final cells = [
      if (hasHpf) cell(0, 'Cut', eq.hpfF, eq.hpfOn),
      for (final band in eq.bands)
        cell(band.band, '${band.band}', band.f, band.on),
    ];
    return LayoutBuilder(builder: (context, box) {
      const least = AppDesign.touchTarget;
      final gap = cells.length * (least + AppDesign.spaceSm) - AppDesign.spaceSm
              <= box.maxWidth
          ? AppDesign.spaceSm
          : AppDesign.spaceXs;
      final room = ((box.maxWidth + gap) / (least + gap)).floor().clamp(1, 99);
      final rows = (cells.length / room).ceil();
      final across = (cells.length / math.max(1, rows)).ceil();
      return Column(spacing: gap, children: [
        for (var row = 0; row < cells.length; row += across)
          SizedBox(
              height: _sideways
                  ? AppDesign.touchTarget
                  : ConsoleSectionRow.twoLinesOf(context),
              child: Row(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  spacing: gap,
                  children: [
                    for (var i = row; i < row + across; i++)
                      Expanded(
                          child: i < cells.length
                              ? cells[i]
                              : const SizedBox.shrink()),
                  ])),
      ]);
    });
  }

  String _shortHz(double f) =>
      f >= 1000 ? '${(f / 1000).toStringAsFixed(f >= 10000 ? 0 : 1).replaceFirst(RegExp(r'\.0$'), '')}k' : f.toStringAsFixed(0);

  // --- plot card -----------------------------------------------------------

  VoidCallback? _power(ChannelStore store) {
    if (!store.supports('eq_on') || store.paramBool('eq_on') == null) {
      return null;
    }
    final bypass = store.linkedEditContext('eq_on');
    return () {
      if (bypass == store.linkedEditContext('eq_on') &&
          store.eq.on == store.paramBool('eq_on')) {
        store.setEqOn(!store.eq.on);
      }
    };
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

  // On a phone on its side, and with one band open instead of all.
  bool _sideways = false, _selectable = false;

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
    final hasHpf =
        store.paramApplies('hpf_on') || store.paramApplies('hpf_freq');
    final selected =
        eq.bands.where((b) => b.band == eq.selectedBand).firstOrNull ??
            eq.bands.firstOrNull;
    // The name, the band switch and the shape of a band need this much.
    const minPanelWidth = AppDesign.touchTarget * 3 +
        AppDesign.spaceSm * 2 +
        AppDesign.spaceMd * 2;
    _sideways = AppDesign.landscapePhone(MediaQuery.sizeOf(context));
    Widget onButton(String leaf, String semanticsLabel) => _PowerKey(
        label: semanticsLabel,
        on: store.paramBool(leaf) == true,
        onTap: store.supports(leaf)
            ? () => store.cmdParam(leaf, store.paramBool(leaf) != true)
            : null);
    List<Widget> filters(ValueChanged<ChannelFocus> onFocus) => [
            if (store.paramApplies('hpf_slope') &&
                parameterChoices(store.paramMetadata('hpf_slope')).isNotEmpty)
              _ParameterChoices(
                      store: store,
                      leaf: 'hpf_slope',
                      label: 'Low cut slope',
                      fallback: '–',
                      onChanged: (value) =>
                          store.cmdParam('hpf_slope', value)),
            if (store.paramApplies('provider:hcf_freq')) ...[
              _InputPreampControl(
                  headed: false,
                  store: store,
                  leaf: 'provider:hcf_freq',
                  label: 'High cut',
                  section: 'Input filters',
                  onFocus: onFocus,
                  trailing: store.paramApplies('provider:hcf_on')
                      ? onButton('provider:hcf_on', 'High cut')
                      : null),
              if (store.paramApplies('provider:hcf_slope')) _ParameterChoices(
                  store: store,
                  leaf: 'provider:hcf_slope',
                  label: 'High cut slope',
                  fallback: '–',
                  onChanged: (value) =>
                      store.cmdParam('provider:hcf_slope', value)),
            ],
    ];
    List<Widget> tool(ValueChanged<ChannelFocus> onFocus) => [
            if (store.paramApplies('provider:filter_model')) ...[
              _ParameterChoices(
                  store: store,
                  leaf: 'provider:filter_model',
                  label: 'Model',
                  fallback: '–',
                  onChanged: (value) =>
                      store.cmdParam('provider:filter_model', value)),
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
                          onFocus: onFocus),
            ],
    ];
    List<Widget> deesser(ValueChanged<ChannelFocus> onFocus) => [
            for (final (leaf, label) in const [
              ('provider:deesser_freq', 'Frequency'),
              ('provider:deesser_thr', 'Threshold'),
              ('provider:deesser_ratio', 'Ratio'),
            ])
              if (store.paramApplies(leaf))
                _InputPreampControl(
                    headed: false,
                    store: store,
                    leaf: leaf,
                    label: label,
                    section: 'De-esser',
                    onFocus: onFocus),
    ];
    final analyzer = ListenableBuilder(
        listenable: Listenable.merge([store.spectrum, store.audioSpectrum]),
        builder: (context, _) => _analyzerMenu(context));
    return LayoutBuilder(builder: (context, bounds) {
      final panels = eq.bands.length + (hasHpf ? 1 : 0);
      final gaps = AppDesign.spaceSm * (panels - 1);
      final row = wide &&
          !_sideways &&
          panels > 0 &&
          (bounds.maxWidth - gaps) / panels >= minPanelWidth;
      _selectable = row;
      return _ProcessorFrame(
          store: store,
          title: 'EQ',
          on: eq.on,
          onToggle: _power(store),
          presets: ProcessorPresetKind.eq,
          end: analyzer,
          more: [
            for (final (label, icon, parts, leaf) in [
              ('Filters', Icons.show_chart, filters, null),
              ('Tool filter', Icons.tune, tool, 'provider:filter_on'),
              ('De-esser', Icons.graphic_eq, deesser, 'provider:deesser_on'),
            ])
              if (parts(widget.onFocus).isNotEmpty)
                ConsoleMoreAction(
                    label,
                    icon,
                    (context) => _openPart(context, store,
                        title: label,
                        onFocus: widget.onFocus,
                        parts: (_, onFocus) => [
                              if (leaf != null)
                                ConsoleSwitchRow(
                                    label: 'On',
                                    semanticLabel: label,
                                    value: store.paramBool(leaf) == true,
                                    onChanged: store.supports(leaf)
                                        ? (on) => store.cmdParam(leaf, on)
                                        : null),
                              ...parts(onFocus),
                            ])),
            ...widget.more,
          ],
          note: eq.responseNote,
          graph: _plot(store, eq),
          panels: [
            if (!row) ...[
              if (panels > 1) _picker(eq, hasHpf),
              if (eq.selectedBand == 0 && hasHpf)
                _bandPanel(0, _hpfSections(alone: true))
              else if (selected != null)
                _bandPanel(selected.band, _bandSections(selected, alone: true)),
            ] else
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
          ]);
    });
  }
}

/// A named choice of the analyzer. Its menu opens beside the key.
class _MenuChoice<T> extends StatelessWidget {
  final String label, value;
  final T? current;
  final List<(T, String)> options;
  final ValueChanged<T>? onChanged;
  const _MenuChoice({
    required this.label,
    required this.value,
    required this.current,
    required this.options,
    required this.onChanged,
  });

  @override
  Widget build(BuildContext context) => Builder(
    builder: (anchor) => ConsoleChoiceRow(
      label: label,
      value: value,
      onTap: switch (onChanged) {
        null => null,
        final change => () async {
          final next = await showAnchoredMenu<T>(anchor, [
            for (final (option, name) in options)
              CheckedPopupMenuItem(
                value: option,
                checked: option == current,
                child: Text(name),
              ),
          ]);
          if (next != null) change(next);
        },
      },
    ),
  );
}

class _RtaSettings extends StatelessWidget {
  final ChannelStore store;
  const _RtaSettings({required this.store});

  @override
  Widget build(BuildContext context) {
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
    return ConsoleGroup(title: 'Shared analyzer', children: [
      for (final row in store.rtaSettings)
        if (row.choices.isNotEmpty)
          _MenuChoice<double>(
            label: row.label,
            value: row.valueLabel ?? '–',
            current: row.value,
            options: [
              for (final choice in row.choices) (choice.value, choice.label),
            ],
            onChanged: !current(row)
                ? null
                : (value) {
                    if (current(row) &&
                        value != row.value &&
                        row.allowsValue(value)) {
                      store.setDestinationControl(row, value);
                    }
                  },
          )
        else if (row.numeric)
          ConsoleChoiceRow(
            label: row.label,
            value: row.valueLabel ?? '–',
            onTap: !current(row)
                ? null
                : () async {
                    var value = row.value!;
                    final selected = await showConsoleDialog<double>(
                      context,
                      builder: (dialogContext) => StatefulBuilder(
                          builder: (dialogContext, setState) =>
                              ConsoleDialog(
                                title: 'Shared analyzer, ${row.label}',
                                scrollable: false,
                                content: Slider(
                                  value: value.clamp(row.min!, row.max!),
                                  min: row.min!,
                                  max: row.max!,
                                  label: value.toStringAsFixed(row.decimals),
                                  onChanged: (next) =>
                                      setState(() => value = next),
                                ),
                                actions: consoleDialogActions(
                                  dialogContext,
                                  confirmLabel: 'Apply',
                                  onConfirm: () =>
                                      Navigator.pop(dialogContext, value),
                                ),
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
