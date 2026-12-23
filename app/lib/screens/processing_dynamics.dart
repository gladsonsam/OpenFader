part of 'channel.dart';

bool _requiresLinkedEdit(Map<String, Object?>? metadata) {
  final rows = metadata?['presentations'];
  return rows is List && rows.whereType<Map>().any((p) => p.containsKey('linked_fields'));
}

class _DynTab extends StatelessWidget {
  final ChannelStore store;
  final DynKind kind;
  final ValueChanged<ChannelFocus> onFocus;
  const _DynTab(
      {required this.store, required this.kind, required this.onFocus});
  @override
  Widget build(BuildContext context) {
    final d = kind == DynKind.gate ? store.gate : store.comp;
    final size = MediaQuery.sizeOf(context);
    final sideways = AppDesign.landscapePhone(size);
    final compact = sideways || size.width < AppDesign.phoneBreakpoint;
    final title = kind == DynKind.gate ? 'Gate' : 'Compressor';
    final listen = store.keyListenFor(store.stripKey, gate: kind == DynKind.gate);
    final presetKind = kind == DynKind.gate
        ? ProcessorPresetKind.gate
        : ProcessorPresetKind.compressor;
    final knobs = _dynKnobs(kind, d);
    final knobMetadata = <String, Map<String, Object?>?>{
      for (final knob in knobs)
        knob.prop: store.paramMetadata('${kind.name}_${knob.prop}'),
      if (kind == DynKind.comp) 'knee': store.paramMetadata('comp_knee'),
    };
    final edits = {
      for (final prop in [...knobMetadata.keys, 'on'])
        prop: store.linkedEditContext('${kind.name}_$prop'),
    };
    bool stillCurrent(String prop) =>
        edits[prop] == store.linkedEditContext('${kind.name}_$prop');
    bool awaiting(String prop) =>
        edits[prop] == null && _requiresLinkedEdit(knobMetadata[prop]) &&
        knobMetadata[prop]?['hidden'] != true &&
        store.paramApplies('${kind.name}_$prop') &&
        !store.supports('${kind.name}_$prop');
    final ratioSteps = parameterChoices(knobMetadata['ratio']);
    bool ratioDraggable(ChannelDynVm d) => ratioSteps.isEmpty ||
        (ratioSteps.length > 1 && parameterStepIndex(ratioSteps, d.ratio) >= 0);
    String ratioText() => kind == DynKind.comp && store.supports('comp_ratio')
        ? _dynLiveText(store, kind, 'ratio')
        : '–';
    _KnobDef? kneeKnob(ChannelDynVm d) {
      final range = d.ranges['knee'];
      return kind == DynKind.comp &&
              store.supports('comp_knee') &&
              knobMetadata['knee']?['hidden'] != true &&
              range != null
          ? _KnobDef('Knee', 'knee', d.knee, range.first, range.last,
              _dynLiveText(store, kind, 'knee'))
          : null;
    }

    final knee = kneeKnob(d);
    ChannelDynVm read() => kind == DynKind.gate ? store.gate : store.comp;
    final target = (
      store.connectionEpoch,
      store.controlAccessEpoch,
      store.stripKey,
      kind,
      d.mode,
      d.auto,
    );
    bool current() =>
        store.connectionEpoch == target.$1 &&
        store.controlAccessEpoch == target.$2 &&
        store.stripKey == target.$3 &&
        store.paramNum('${kind.name}_mode') == d.mode &&
        store.paramBool('${kind.name}_auto') == d.auto;
    final graphKey = ValueKey((target, Object.hashAll(ratioSteps),
        edits['thr'], edits['range'], edits['makeup'], edits['ratio']));
    final visibleKnobs = [
      for (final knob in knobs)
        if ((store.supports('${kind.name}_${knob.prop}') || awaiting(knob.prop)) &&
            knobMetadata[knob.prop]?['hidden'] != true)
          knob,
    ];
    final visibleKnobProps = <String>{
      for (final knob in visibleKnobs) knob.prop,
    };
    final releaseControls = {
      for (final prop in visibleKnobProps)
        if (edits[prop] != null)
          prop: ParameterGrid.fromMetadata(knobMetadata[prop]),
    };
    final limit = knobMetadata['ratio']?['limiter_value'];
    final knobByProp = <String, _KnobDef>{
      for (final knob in visibleKnobs) knob.prop: knob,
    };
    void focus(_KnobDef k) => onFocus(_parameterFocus(
        store,
        '${kind.name}_${k.prop}',
        title,
        k.label,
        () => _dynLiveText(store, kind, k.prop),
        (v) => store.setDynParam(kind, k.prop, v),
        steps: k.prop == 'ratio' || k.prop == 'knee'
            ? parameterChoices(knobMetadata[k.prop])
            : const []));
    void apply(_KnobDef k, double v) {
      if (!current() || !stillCurrent(k.prop) ||
          !store.supports('${kind.name}_${k.prop}')) {
        return;
      }
      store.setDynParam(kind, k.prop, v);
      focus(k);
    }

    String controlText(_KnobDef k) =>
        parameterValueLabel(
            store.paramMetadata('${kind.name}_${k.prop}'), k.value) ??
        k.text;
    Color sliderColor() => kind == DynKind.gate
        ? ConsolePalette.of(context).processingBlue
        : ConsolePalette.of(context).processingPurple;
    Widget choiceControl(_KnobDef k, List<ParameterChoice> steps) {
      final isStepControl = k.prop == 'ratio' || k.prop == 'knee';
      final index = parameterStepIndex(steps, k.value);
      final stepped = k.prop == 'ratio' &&
          steps.length >= 2 &&
          d.ranges[k.prop] != null &&
          index >= 0;
      if (!stepped) {
        return _ParameterChoices(
            store: store,
            leaf: '${kind.name}_${k.prop}',
            label: k.label,
            fallback: isStepControl
                ? _dynLiveText(store, kind, k.prop)
                : controlText(k),
            enabled: !isStepControl || d.ranges[k.prop] != null,
            onOpened: isStepControl ? () => focus(k) : null,
            onChanged: (v) => apply(k, v));
      }
      final reset = knobMetadata[k.prop]?['default'];
      final resetIndex =
          parameterStepIndex(steps, reset is num ? reset.toDouble() : null);
      // The slider coordinate is the provider's choice index.
      void choose(double v) {
        final next = steps[v.round().clamp(0, steps.length - 1)].value;
        if (next != store.paramNum('${kind.name}_${k.prop}')) apply(k, next);
      }

      final release = edits[k.prop] != null;
      return ConsoleSlider(
          key: ValueKey((target, Object.hashAll(steps), edits[k.prop])),
          label: k.label,
          text: steps[index].label,
          format: (v) =>
              steps[v.round().clamp(0, steps.length - 1)].label,
          value: index.toDouble(),
          min: 0,
          max: (steps.length - 1).toDouble(),
          headed: true,
          oneLine: sideways,
          resetEnabled: resetIndex >= 0,
          resetValue: resetIndex >= 0 ? resetIndex.toDouble() : null,
          color: sliderColor(),
          onFocus: () => focus(k),
          onChanged: release ? (_) {} : choose,
          onChangeEnd: release ? choose : null);
    }

    Widget controlNow(_KnobDef k) {
      if (awaiting(k.prop)) {
        return ConsoleReadoutRow(
            label: k.label,
            value: store.localAccessMessage('${kind.name}_${k.prop}') ??
                '–');
      }
      final steps = parameterChoices(knobMetadata[k.prop]);
      if (steps.isNotEmpty) return choiceControl(k, steps);
      final edit = edits[k.prop];
      final grid = ParameterGrid.fromMetadata(knobMetadata[k.prop]);
      // A linked edit commits once on release to every reviewed input.
      void commit(double v) => apply(k, grid?.snap(v) ?? v);
      return ConsoleSlider(
          key: ValueKey((target, k.prop, edit)),
          label: k.label,
          text: k.prop == 'ratio' ? ratioText() : controlText(k),
          spoken: (v) =>
              _dynReadout(k.prop, grid?.snap(v) ?? v, knobMetadata[k.prop]),
          value: k.value,
          resetValue: numericResetValue(k.min, k.max,
              nativeDefault: knobMetadata[k.prop]?['default']),
          min: k.min,
          max: k.max,
          headed: true,
          oneLine: sideways,
          color: sliderColor(),
          enabled: d.ranges[k.prop] != null,
          trailing: edit?.paired == true ? const _LinkedEditIcon() : null,
          onFocus: () => focus(k),
          onChanged: edit == null ? commit : (_) {},
          onChangeEnd: edit == null ? null : commit);
    }

    // A drag moves its own row and the graph, not the page.
    Widget control(_KnobDef k) => ListenableBuilder(
        listenable: store.valueChangesOf('${kind.name}_${k.prop}'),
        builder: (context, _) {
          final d = read();
          final now = k.prop == 'knee'
              ? kneeKnob(d)
              : _dynKnobs(kind, d).where((v) => v.prop == k.prop).firstOrNull;
          return controlNow(now ?? k);
        });

    return LayoutBuilder(builder: (context, bounds) {
      final kneeMeta = store.paramMetadata('comp_knee');
      final hasKnee = kind == DynKind.comp &&
          kneeMeta?['hidden'] != true &&
          (knee != null || store.paramApplies('comp_knee'));
      final kneeChoices = hasKnee && parameterChoices(kneeMeta).isNotEmpty;
      // A numeric knee sits with the other processor controls.
      final controlKnobs = [
        ...visibleKnobs,
        if (!kneeChoices && (knee != null || awaiting('knee')))
          knee ?? _KnobDef('Knee', 'knee', 0, 0, 1, '–'),
      ];
      final plot = ListenableBuilder(listenable: store.valueChanges, builder: (context, _) {
        final d = read();
        final ratioNow = ratioText();
        return AnimatedBuilder(
              // Only what the graph shows below.
              animation: store.hasDynamicsMeters
                  ? store.dynamicsMeters
                  : Listenable.merge([
                      store.levelDb,
                      store.reductionChanges,
                    ]),
              builder: (context, _) {
                final meters = store.dynamicsMeters.value;
                final gate = kind == DynKind.gate;
                final measuredReduction =
                    gate ? meters?.gateReduction : meters?.compReduction;
                return _DynamicsGraph(
                    key: graphKey,
                    dyn: d,
                    ratioSteps: ratioSteps,
                    ratioText: ratioNow,
                    ratioLimit: limit is num ? limit : null,
                    releaseControls: releaseControls,
                    measured: store.hasDynamicsMeters,
                    level: store.hasDynamicsMeters
                        ? (gate ? meters?.gateIn : meters?.compIn)
                        : store.levelDb.value,
                    output: gate ? meters?.gateOut : meters?.compOut,
                    reduction: store.hasDynamicsMeters
                        ? (measuredReduction == null ? null : -measuredReduction)
                        : store.grDb(kind),
                    compact: compact,
                    enabled: (prop) =>
                        d.ranges[prop] != null &&
                        visibleKnobProps.contains(prop) &&
                        (prop != 'ratio' || ratioDraggable(d)),
                    onFocus: (prop) {
                      final knob = knobByProp[prop];
                      if (knob != null) focus(knob);
                    },
                    onChanged: (prop, v) {
                      final knob = knobByProp[prop];
                      if (knob != null) apply(knob, v);
                    });
              });
      });
      return _ProcessorFrame(
          store: store,
          title: title,
          on: d.on,
          onToggle: store.supports('${kind.name}_on')
              ? () {
                  if (current() &&
                      stillCurrent('on') &&
                      store.paramBool('${kind.name}_on') == d.on) {
                    store.setDynOn(kind, !d.on);
                  }
                }
              : null,
          presets: presetKind,
          end: listen == null
              ? null
              : KeyListenButton(store: store, control: listen),
          note: store.dynamicsMetersUnavailableReason,
          graph: plot,
          panels: [
            if (controlKnobs.isNotEmpty || kneeChoices)
              ConsoleSections(children: [Padding(
                  padding: sideways
                      ? const EdgeInsets.symmetric(
                          horizontal: AppDesign.spaceMd,
                          vertical: AppDesign.spaceXs)
                      : AppDesign.panelPadding,
                  // The value rows flow into as many columns as keep
                  // a usable track; the count follows the provider's own list.
                  child: LayoutBuilder(builder: (context, grid) {
                    const gap = AppDesign.spaceXl;
                    const minColumn = AppDesign.inlineLabelWidth +
                        AppDesign.inlineTrackMin;
                    final columns = ((grid.maxWidth + gap) / (minColumn + gap))
                        .floor()
                        .clamp(1, math.min(
                                3, controlKnobs.length + (kneeChoices ? 1 : 0)));
                    final width = (grid.maxWidth - gap * (columns - 1)) / columns;
                    return Wrap(spacing: gap, runSpacing: sideways ? 0 : AppDesign.spaceXs, children: [
                      for (final knob in controlKnobs)
                        SizedBox(
                            width: width,
                            child: ConstrainedBox(
                                constraints: const BoxConstraints(
                                    minHeight: AppDesign.touchTarget),
                                child: control(knob))),
                      if (kneeChoices)
                        SizedBox(width: width, child: Row(children: [
                  const SizedBox(
                    width: AppDesign.inlineLabelWidth,
                    child: ConsoleText('Knee',
                        role: ConsoleTextRole.body,
                        tone: ConsoleTextTone.muted),
                  ),
                  const SizedBox(width: AppDesign.spaceSm),
                  Expanded(
                    child: ListenableBuilder(
                        listenable: store.valueChangesOf('comp_knee'),
                        builder: (context, _) => _ChoiceKey(
                            store: store,
                            leaf: 'comp_knee',
                            label: 'Knee',
                            onChanged: (value) {
                              if (current() &&
                                  stillCurrent('knee') &&
                                  store.supports('comp_knee')) {
                                store.setDynParam(DynKind.comp, 'knee', value);
                              }
                            })),
                  ),
                ])),
                    ]);
                  }))]),
            _AdvancedDynamics(
                store: store, kind: kind, compact: compact, onFocus: onFocus),
          ]);
    });
  }
}

/// Controls are offered only when the active provider describes their values.
class _AdvancedDynamics extends StatelessWidget {
  final ChannelStore store;
  final DynKind kind;
  final bool compact;
  final ValueChanged<ChannelFocus> onFocus;
  const _AdvancedDynamics(
      {required this.store,
      required this.kind,
      required this.compact,
      required this.onFocus});

  @override
  Widget build(BuildContext context) {
    final prefix = kind.name;
    final palette = ConsolePalette.of(context);
    final enums = <(String, String)>[
      ('mode', 'Mode'),
      if (kind == DynKind.comp) ...[
        ('det', 'Detector'),
        ('env', 'Envelope'),
      ],
      ('key_src', 'Key source'),
      ('key_tap', 'Key tap'),
      ('filter_type', 'Key filter type'),
    ];
    final numbers = <(String, String, String)>[
      if (kind == DynKind.comp) ...[
        ('hold', 'Hold', 'ms'),
        ('mix', 'Mix', '%'),
      ],
      ('filter_freq', 'Key frequency', 'Hz'),
      ('filter_q', 'Key Q', ''),
    ];
    final toggles = <(String, String)>[
      if (kind == DynKind.comp) ('auto', 'Auto time'),
      ('filter_on', 'Key filter'),
    ];
    Object target(String leaf) => (
          store.stripKey,
          store.connectionEpoch,
          store.controlAccessEpoch,
          leaf,
          dynamicsEditContext(leaf, store.paramNum, store.paramBool),
          store.linkedEditContext(leaf),
        );
    final controls = <Widget>[];
    void unavailable(String leaf, String label) {
      final metadata = store.paramMetadata(leaf);
      if (store.paramApplies(leaf) && metadata?['hidden'] != true &&
          _requiresLinkedEdit(metadata)) {
        controls.add(ConsoleReadoutRow(
            label: label, value: store.localAccessMessage(leaf) ?? '–'));
      }
    }
    for (final (prop, label) in enums) {
      final leaf = '${prefix}_$prop';
      if (store.supports(leaf) &&
          parameterChoices(store.paramMetadata(leaf)).isNotEmpty) {
        controls.add(_ParameterChoices(
            store: store,
            leaf: leaf,
            label: label,
            fallback: '-',
            onChanged: (value) => store.cmdParam(leaf, value)));
      } else {
        unavailable(leaf, label);
      }
    }
    for (final (prop, label) in toggles) {
      final leaf = '${prefix}_$prop';
      if (!store.supports(leaf)) {
        unavailable(leaf, label);
        continue;
      }
      final value = store.paramBool(leaf);
      final current = target(leaf);
      final paired = store.linkedEditContext(leaf)?.paired == true;
      void update(bool next) {
        if (current == target(leaf) && store.paramBool(leaf) == value) {
          store.cmdParam(leaf, next);
        }
      }

      controls.add(KeyedSubtree(
          key: ValueKey(current),
          child: Row(children: [
            Expanded(
                child: ConsoleText(label,
                    role: ConsoleTextRole.body,
                    tone: ConsoleTextTone.muted)),
            if (paired) const _LinkedEditIcon(),
            ConsoleSwitch(
                label: paired ? '$label, linked pair' : label,
                value: value ?? false,
                onChanged: value == null ? null : (_) => update(!value)),
          ])));
    }
    for (final (prop, label, unit) in numbers) {
      final leaf = '${prefix}_$prop';
      final range = _controlRange(store, leaf);
      if (range == null) {
        unavailable(leaf, label);
        continue;
      }
      final value = store.paramNum(leaf)!;
      final metadata = store.paramMetadata(leaf);
      final grid = ParameterGrid.fromMetadata(metadata);
      if (metadata?['grid'] != null && grid == null) continue;
      final current = target(leaf);
      final edit = store.linkedEditContext(leaf);
      String format(double live) {
        final amount = switch (prop) {
          'hold' => _timeAmount(live),
          'filter_q' => live.toStringAsFixed(2),
          'filter_freq' when live < 1000 => live.toStringAsFixed(1),
          _ => live.toStringAsFixed(0),
        };
        return unit.isEmpty ? amount : '$amount $unit';
      }

      String readout() {
        final live = store.sentParam(leaf)?.value ?? store.paramNum(leaf);
        return live == null || !live.isFinite ? '–' : format(live);
      }

      void focus() => onFocus(_parameterFocus(
          store,
          leaf,
          kind == DynKind.gate ? 'Gate' : 'Compressor',
          label,
          readout,
          (v) => store.cmdParam(leaf, v)));
      void commit(double v) {
        if (current != target(leaf) || !store.supports(leaf)) return;
        store.cmdParam(leaf, grid?.snap(v) ?? v);
        focus();
      }
      controls.add(ListenableBuilder(
          listenable: store.valueChangesOf(leaf),
          builder: (context, _) => ConsoleSlider(
              key: ValueKey(current),
              label: label,
              text: readout(),
              spoken: (v) => format(grid?.snap(v) ?? v),
              trailing: edit?.paired == true ? const _LinkedEditIcon() : null,
              value: store.sentParam(leaf)?.value ??
                  store.paramNum(leaf) ?? value,
              sent: store.sentParam(leaf) != null,
              resetValue: numericResetValue(range.first, range.last,
                  nativeDefault: metadata?['default']),
              min: range.first,
              max: range.last,
              headed: true,
              oneLine: AppDesign.landscapePhone(MediaQuery.sizeOf(context)),
              color: kind == DynKind.gate
                  ? palette.processingBlue
                  : palette.processingPurple,
              onFocus: focus,
              // A linked edit commits once on release to every reviewed input.
              onChanged: edit == null ? commit : (_) {},
              onChangeEnd: edit == null ? null : commit)));
    }
    if (controls.isEmpty) return const SizedBox.shrink();
    final summary = [
      for (final (prop, _) in enums)
        if ((prop == 'mode' || prop == 'det') &&
            store.supports('${prefix}_$prop'))
          _choiceText(store, '${prefix}_$prop', ''),
      if (kind == DynKind.comp &&
          store.supports('comp_auto') &&
          store.paramBool('comp_auto') == true)
        'Auto',
    ].where((text) => text.isNotEmpty).join(' · ');
    return ConsoleSections(children: [ExpansionTile(
            shape: const Border(),
            key: PageStorageKey(('advanced-dynamics', store.stripKey, kind)),
            title: Semantics(
                button: true,
                label: 'Advanced',
                value: summary,
                excludeSemantics: true,
                child: Row(children: [
              const ConsoleText('Advanced',
                  role: ConsoleTextRole.sectionTitle),
              if (summary.isNotEmpty) ...[
                const SizedBox(width: AppDesign.spaceSm),
                Expanded(
                    child: Text(summary,
                        textAlign: TextAlign.end,
                        style: consoleTextStyle(
                            context, ConsoleTextRole.body))),
              ],
            ])),
            tilePadding:
                const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
            childrenPadding: const EdgeInsets.fromLTRB(
                AppDesign.spaceMd, 0, AppDesign.spaceMd, AppDesign.spaceMd),
            children: [
              LayoutBuilder(builder: (context, bounds) {
                final columns = compact
                    ? 1
                    : bounds.maxWidth >= AppDesign.settingsSidebarBreakpoint
                        ? 3
                        : 2;
                const gap = AppDesign.spaceMd;
                final width = (bounds.maxWidth - gap * (columns - 1)) / columns;
                return Wrap(spacing: gap, runSpacing: gap, children: [
                  for (final control in controls)
                    SizedBox(width: width, child: control),
                ]);
              }),
            ])]);
  }
}

String _choiceText(ChannelStore store, String leaf, String fallback) {
  final choices = parameterChoices(store.paramMetadata(leaf));
  final index = parameterStepIndex(choices, store.paramNum(leaf));
  return index < 0 ? fallback : choices[index].label;
}

/// A menu may outlive a model change or a channel switch; the returned check
/// accepts a value only for the same strip, connection and choice list.
bool Function(double) _choiceStillValid(ChannelStore store, String leaf) {
  final stripKey = store.stripKey;
  final epoch = store.connectionEpoch;
  return (value) =>
      store.stripKey == stripKey &&
      store.connectionEpoch == epoch &&
      store.supports(leaf) &&
      parameterChoices(store.paramMetadata(leaf))
          .any((c) => (c.value - value).abs() < .0001);
}

/// Footer key that opens the provider's own choice list for one parameter.
class _ChoiceKey extends StatelessWidget {
  final ChannelStore store;
  final String leaf, label;
  final ValueChanged<double> onChanged;
  const _ChoiceKey(
      {required this.store,
      required this.leaf,
      required this.label,
      required this.onChanged});

  @override
  Widget build(BuildContext context) {
    final enabled = store.supports(leaf);
    final stillValid = _choiceStillValid(store, leaf);
    final shown = _choiceText(store, leaf, label);
    return Builder(
        builder: (keyContext) => ConsoleKey(
            expand: true,
            label: label,
            semanticLabel: '$label, $shown',
            unavailableReason: '$label is not available now',
            glyph: ConsoleSelectFace(shown),
            onPressed: !enabled
                ? null
                : () async {
                    final box = keyContext.findRenderObject() as RenderBox;
                    final overlay = Overlay.of(keyContext)
                        .context
                        .findRenderObject() as RenderBox;
                    final origin = box.localToGlobal(Offset.zero, ancestor: overlay);
                    final position = RelativeRect.fromRect(
                        origin & box.size, Offset.zero & overlay.size);
                    final value = await showMenu<double>(
                        context: keyContext,
                        position: position,
                        color: ConsolePalette.of(keyContext).processingPanel,
                        items: [
                          for (final choice
                              in parameterChoices(store.paramMetadata(leaf)))
                            PopupMenuItem(
                                value: choice.value,
                                child: Text(choice.label,
                                    style: consoleTextStyle(keyContext,
                                        ConsoleTextRole.controlLabel))),
                        ]);
                    if (value != null && stillValid(value)) onChanged(value);
                  }));
  }
}

/// Shared choice control: labels and values come entirely from the provider.
class _ParameterChoices extends StatelessWidget {
  final ChannelStore store;
  final String leaf, label, fallback;
  final bool valueOnly;
  final bool enabled;
  final VoidCallback? onOpened;
  final ValueChanged<double> onChanged;
  const _ParameterChoices(
      {required this.store,
      required this.leaf,
      required this.label,
      required this.fallback,
      this.valueOnly = false,
      this.enabled = true,
      this.onOpened,
      required this.onChanged});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final choices = parameterChoices(store.paramMetadata(leaf));
    final enabled = this.enabled && store.supports(leaf) && choices.isNotEmpty;
    final stripKey = store.stripKey;
    final epoch = store.connectionEpoch;
    final access = store.controlAccessEpoch;
    Object? contextAtOpen() =>
        dynamicsEditContext(leaf, store.paramNum, store.paramBool);
    final processor = contextAtOpen();
    final edit = store.linkedEditContext(leaf);
    final before = store.paramNum(leaf);
    final button = PopupMenuButton<double>(
        // PopupMenuButton can otherwise deliver an old menu selection
        // through the callback of a subsequently rebuilt control.
        key: processor == null && edit == null
            ? null
            : ValueKey((
                stripKey,
                epoch,
                access,
                leaf,
                processor,
                edit,
                before,
                Object.hashAll(choices)
              )),
        initialValue: (processor != null || valueOnly) &&
                parameterStepIndex(choices, before) >= 0
            ? before
            : null,
        popUpAnimationStyle: AnimationStyle.noAnimation,
        enabled: enabled,
        tooltip: '',
        color: palette.processingPanel,
        onOpened: onOpened,
        onSelected: (value) {
          // A menu may outlive a model change or a channel switch.
          if (store.stripKey == stripKey &&
              store.connectionEpoch == epoch &&
              store.controlAccessEpoch == access &&
              store.linkedEditContext(leaf) == edit &&
              (processor == null ||
                  (processor == contextAtOpen() &&
                      before == store.paramNum(leaf))) &&
              store.supports(leaf) &&
              listEquals(
                  choices, parameterChoices(store.paramMetadata(leaf))) &&
              choices.any((c) => c.value == value)) {
            onChanged(value);
          }
        },
        itemBuilder: (context) => [
              for (final choice in choices)
                PopupMenuItem(
                    value: choice.value,
                    child: Text(choice.label,
                        style: consoleTextStyle(
                            context, ConsoleTextRole.controlLabel))),
            ],
        child: ExcludeSemantics(
          child: valueOnly
              ? ConstrainedBox(
                  constraints:
                      const BoxConstraints(minWidth: 44, minHeight: 44),
                  child: Center(
                    widthFactor: 1,
                    child: DecoratedBox(
                      decoration: BoxDecoration(
                          color: palette.processingPanel,
                          borderRadius: AppDesign.radius),
                      child: Padding(
                        padding: const EdgeInsets.fromLTRB(8, 5, 4, 5),
                        child: Row(mainAxisSize: MainAxisSize.min, children: [
                          Flexible(
                              child: Text(_choiceText(store, leaf, fallback),
                                  style: consoleTextStyle(context, ConsoleTextRole.body))),
                          if (edit?.paired == true) const _LinkedEditIcon(),
                          Icon(Icons.arrow_drop_down,
                              size: 18, color: palette.mutedText),
                        ]),
                      ),
                    ),
                  ),
                )
              // Painted only: the menu around it takes the tap.
              : IgnorePointer(
                  child: _ValueKey(
                      label: label,
                      value: _choiceText(store, leaf, fallback),
                      linked: edit?.paired == true,
                      onTap: enabled ? () {} : null)),
        ));
    // Expose the menu action and its current choice as one focusable control.
    // The visible caption and the long-press hint must not read twice.
    final control = Tooltip(
        message: label,
        excludeFromSemantics: true,
        child: MergeSemantics(
            child: Semantics(
                label: edit?.paired == true ? '$label, linked pair' : label,
                value: _choiceText(store, leaf, fallback),
                button: true,
                enabled: enabled,
                child: button)));
    return valueOnly ? control : _ValueRow(label: label, child: control);
  }
}

/// Plot, then its own dB-scale gutter, then the three meters. Every padding is
/// pixel based and clears the node radius so no handle covers a label or meter.
class _DynamicsGeometry {
  final Size size;
  final bool compact;
  const _DynamicsGeometry(this.size, this.compact);
  double get handleRadius => graphNodeBaseRadius(compact: compact);
  double get labelWidth => compact ? 24 : 32;
  double get meterWidth => compact ? 24 : 32;
  double get meterGap => compact ? AppDesign.spaceSm : AppDesign.spaceMd;
  double get left => handleRadius + AppDesign.spaceSm;
  double get top => handleRadius + AppDesign.spaceXs;
  double get bottomPad => handleRadius + AppDesign.spaceXl;
  double get gutter =>
      handleRadius + AppDesign.spaceXs + labelWidth + AppDesign.spaceSm;
  double get metersWidth => meterWidth * 3 + meterGap * 2;
  double get width => math.max(
      1, size.width - left - gutter - metersWidth - AppDesign.spaceMd);
  double get height => math.max(1, size.height - top - bottomPad);
  double x(double db) => left + (db + 80) / 80 * width;
  double y(double db) => top - db.clamp(-80, 0) / 80 * height;
  double get scaleX => left + width + handleRadius + AppDesign.spaceXs + labelWidth / 2;
  double get labelY => top + height + handleRadius + AppDesign.spaceSm + AppDesign.spaceXs;
  double meterX(int i) => left + width + gutter + i * (meterWidth + meterGap);
  Offset anchor(ChannelDynVm d, String prop) => switch (prop) {
        'thr' =>
          Offset(x(d.thr), y(d.thr + (d.kind == DynKind.comp ? d.makeup : 0))),
        'ratio' => Offset(x(0), y(compOut(d, 0))),
        'range' => Offset(x(d.thr), y(d.thr - d.range)),
        _ => Offset(x(-80), y(-80 + d.makeup)),
      };
  // Keep nearby controls independently readable and touchable. Drags use deltas,
  // so moving the handle away from its curve point does not change its value.
  Offset node(ChannelDynVm d, String prop) {
    final point = anchor(d, prop);
    if (d.kind != DynKind.comp || prop != 'thr') return point;
    final spacing = math.max(52.0, AppDesign.graphNodeHitRadius * 2 - 4);
    var x = point.dx;
    for (final other in ['ratio', 'makeup']) {
      if (other == 'ratio' && d.ranges['ratio'] == null) continue;
      final fixed = anchor(d, other);
      final dy = point.dy - fixed.dy;
      if (dy.abs() >= spacing) continue;
      final dx = math.sqrt(spacing * spacing - dy * dy);
      if ((x - fixed.dx).abs() < dx) {
        x = fixed.dx + (other == 'ratio' ? -dx : dx);
      }
    }
    return Offset(x, point.dy);
  }

  List<String> handles(ChannelDynVm d) => [
        if (d.kind == DynKind.gate &&
            d.steppedGate &&
            d.ranges['range'] != null &&
            d.thr - d.range >= -80 &&
            d.range / 80 * height >= 44)
          'range',
        if (d.ranges['thr'] != null) 'thr',
        if (d.kind == DynKind.comp) ...[
          if (d.ranges['makeup'] != null) 'makeup',
          if (d.ranges['ratio'] != null) 'ratio',
        ],
      ];
}

class _DynamicsGraph extends StatefulWidget {
  final ChannelDynVm dyn;
  final List<ParameterChoice> ratioSteps;
  final String ratioText;
  final num? ratioLimit;
  /// Linked controls preview a drag and commit once on release.
  final Map<String, ParameterGrid?> releaseControls;
  final double? level, output, reduction;
  final bool measured;
  final bool compact;
  final bool Function(String) enabled;
  final ValueChanged<String> onFocus;
  final void Function(String, double) onChanged;
  const _DynamicsGraph(
      {super.key,
      required this.dyn,
      required this.ratioSteps,
      required this.ratioText,
      required this.ratioLimit,
      required this.releaseControls,
      required this.level,
      this.output,
      this.measured = false,
      required this.reduction,
      required this.compact,
      required this.enabled,
      required this.onFocus,
      required this.onChanged});
  @override
  State<_DynamicsGraph> createState() => _DynamicsGraphState();
}

class _DynamicsGraphState extends State<_DynamicsGraph> {
  double? _drag;
  int? _pointer;
  // Last touched handle (focus ring) and the handle held right now.
  final ValueNotifier<String?> _held = ValueNotifier<String?>(null);
  String? _focused;
  (String, double)? _preview;

  /// Puts back a value that changed while it was dragged.
  VoidCallback? _undo;

  @override
  void dispose() {
    _held.dispose();
    super.dispose();
  }

  void _move(String prop, double value) {
    if (!widget.releaseControls.containsKey(prop)) {
      final from = _value(prop);
      _undo ??= () => widget.onChanged(prop, from);
      widget.onChanged(prop, value);
      return;
    }
    final snapped = widget.releaseControls[prop]?.snap(value) ?? value;
    final preview = (prop, snapped);
    if (_preview != preview) setState(() => _preview = preview);
  }

  double _value(String prop) => switch (prop) {
        'thr' => widget.dyn.thr,
        'ratio' => widget.dyn.ratio,
        'range' => widget.dyn.range,
        _ => widget.dyn.makeup,
      };

  void _finish({bool commit = false}) {
    if (!commit) _undo?.call();
    _undo = null;
    _pointer = null;
    _drag = null;
    _held.value = null;
    final preview = _preview;
    if (preview == null) return;
    setState(() => _preview = null);
    if (commit && widget.enabled(preview.$1)) {
      widget.onChanged(preview.$1, preview.$2);
    }
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(builder: (context, box) {
        final size = box.biggest;
        final geom = _DynamicsGeometry(size, widget.compact);
        final preview = _preview;
        final shown = preview == null
            ? widget.dyn
            : widget.dyn
                .previewHandle(preview.$1, preview.$2, widget.ratioLimit);
        final ratioStep = parameterStepIndex(widget.ratioSteps, shown.ratio);
        return Stack(clipBehavior: Clip.none, children: [
              Positioned.fill(
                  child: Semantics(
                      container: true,
                      label: 'Dynamics graph',
                      hint: 'Drag a handle, or set the same values in the controls beside it.',
                      child: CustomPaint(
                      painter: _DisplayPainter(ConsolePalette.of(context)),
                      foregroundPainter: _DynamicsPainter(
                          shown,
                          widget.level,
                          widget.reduction,
                          widget.output,
                          widget.measured,
                          widget.compact,
                          ConsolePalette.of(context).display,
                          _held,
                          _focused)))),
              for (final prop in geom.handles(widget.dyn))
                Positioned(
                    left: (geom.node(shown, prop).dx - AppDesign.graphNodeHitRadius)
                        .clamp(0, size.width - AppDesign.graphNodeHitRadius * 2),
                    top: (geom.node(shown, prop).dy - AppDesign.graphNodeHitRadius)
                        .clamp(0, size.height - AppDesign.graphNodeHitRadius * 2),
                    width: AppDesign.graphNodeHitRadius * 2,
                    height: AppDesign.graphNodeHitRadius * 2,
                    // The controls below tell and set the same values.
                    child: ExcludeSemantics(
                        child: Semantics(
                        slider: true,
                        label: switch (prop) {
                          'thr' => 'Threshold',
                          'ratio' => 'Ratio',
                          'range' => 'Range',
                          _ => 'Gain'
                        },
                        value: switch (prop) {
                          'thr' => '${shown.thr} dB',
                          'ratio' when ratioStep >= 0 => widget.ratioSteps[ratioStep].label,
                          'ratio' => widget.ratioText,
                          'range' => '${shown.range} dB',
                          _ => '${shown.makeup} dB'
                        },
                        enabled: widget.enabled(prop),
                        child: !widget.enabled(prop)
                            ? const SizedBox.expand()
                            : U4GraphTouchSurface(
                                onDown: (event) {
                                  if (_pointer != null) {
                                    _finish();
                                    return;
                                  }
                                  _pointer = event.pointer;
                                  widget.onFocus(prop);
                                  _held.value = prop;
                                  setState(() => _focused = prop);
                                  _drag = switch (prop) {
                                    'ratio' when widget.ratioSteps.isNotEmpty =>
                                      parameterStepIndex(widget.ratioSteps,
                                              widget.dyn.ratio)
                                          .toDouble(),
                                    _ => _value(prop),
                                  };
                                },
                                onMove: (event) {
                                  if (_pointer != event.pointer ||
                                      _drag == null) {
                                    return;
                                  }
                                  final range = widget.dyn.ranges[prop];
                                  if (range == null) return;
                                  // Accumulate fractional motion on the index,
                                  // emitting only a newly crossed native step.
                                  final steps = widget.ratioSteps;
                                  if (prop == 'ratio' && steps.isNotEmpty) {
                                    final previous = _drag!.round();
                                    final last = (steps.length - 1).toDouble();
                                    _drag = (_drag! +
                                            event.delta.dy / geom.height * last)
                                        .clamp(0.0, last);
                                    final next = _drag!.round();
                                    if (next != previous) {
                                      _move(prop, steps[next].value);
                                    }
                                    return;
                                  }
                                  final delta = prop == 'thr'
                                      ? event.delta.dx / geom.width * 80
                                      : prop == 'range'
                                          ? event.delta.dy / geom.height * 80
                                          : -event.delta.dy /
                                              geom.height *
                                              (prop == 'ratio'
                                                  ? -(range.last - range.first)
                                                  : 80);
                                  _drag = (_drag! + delta)
                                      .clamp(range.first, range.last);
                                  _move(prop, _drag!);
                                },
                                onUp: (event) {
                                  if (_pointer == event.pointer) {
                                    _finish(commit: true);
                                  }
                                },
                                onCancel: (_) => _finish(),
                                child: const SizedBox.expand())))),
            ]);
      });
}

/// The display a graph lies on.
class _DisplayPainter extends CustomPainter {
  final ConsolePalette palette;
  const _DisplayPainter(this.palette);
  @override
  void paint(Canvas canvas, Size size) => canvas.drawRRect(
      AppDesign.radius
          .toRRect((Offset.zero & size).inflate(AppDesign.spaceXs)),
      Paint()..color = palette.displayGround);
  @override
  bool shouldRepaint(_DisplayPainter old) => old.palette != palette;
}

class _DynamicsPainter extends CustomPainter {
  final ConsolePalette palette;
  final ChannelDynVm dyn;
  final double? level, reduction, output;
  final bool measured, compact;
  final ValueListenable<String?> held;
  final String? focused;
  _DynamicsPainter(this.dyn, this.level, this.reduction, this.output,
      this.measured, this.compact, this.palette, this.held, this.focused)
      : super(repaint: held);
  @override
  void paint(Canvas canvas, Size size) {
    final g = _DynamicsGeometry(size, compact);
    void text(String value, Offset at, {Color? color, double? font}) {
      final t = TextPainter(
          text: TextSpan(
              text: value,
              style: AppDesign.type(font ?? (compact ? 10 : 14),
                  color: color ?? palette.mutedText, weight: FontWeight.w500)),
          textDirection: TextDirection.ltr)
        ..layout();
      t.paint(canvas, at - Offset(t.width / 2, t.height / 2));
    }

    for (var db = -80.0; db <= 0; db += 10) {
      canvas.drawLine(Offset(g.x(db), g.top), Offset(g.x(db), g.top + g.height),
          Paint()..color = palette.linePanel);
      canvas.drawLine(
          Offset(g.left, g.y(db)),
          Offset(g.left + g.width, g.y(db)),
          Paint()..color = palette.linePanel);
      // Thin the labels to every 20 dB when 10 dB steps would touch.
      final fits = g.width / 8 >= (compact ? 30 : 40);
      if (fits || db % 20 == 0) {
        text('${db.toInt()}${db == 0 ? ' dB' : ''}', Offset(g.x(db), g.labelY));
      }
      if (g.height / 8 >= (compact ? 14 : 18) || db % 20 == 0) {
        text('${db.toInt()}', Offset(g.scaleX, g.y(db)));
      }
    }
    canvas.drawLine(
        Offset(g.x(-80), g.y(-80)),
        Offset(g.x(0), g.y(0)),
        Paint()
          ..color = palette.panShape
          ..strokeWidth = 1.5);
    final curve = Path();
    if (dyn.kind == DynKind.gate && dyn.hasGateCurve) {
      final points = dynCurve(dyn);
      curve.moveTo(g.x(points.first.$1), g.y(points.first.$2));
      for (final point in points.skip(1)) {
        curve.lineTo(g.x(point.$1), g.y(point.$2));
      }
    } else if (dyn.kind == DynKind.gate) {
      curve.moveTo(g.x(dyn.thr), g.y((dyn.thr - dyn.range).clamp(-80, 0)));
      curve.lineTo(g.x(dyn.thr), g.y(dyn.thr));
      curve.lineTo(g.x(0), g.y(0));
    } else {
      for (var i = 0; i <= 160; i++) {
        final x = -80 + i / 2;
        if (i == 0) {
          curve.moveTo(g.x(x), g.y(compOut(dyn, x)));
        } else {
          curve.lineTo(g.x(x), g.y(compOut(dyn, x)));
        }
      }
    }
    final fill = Path.from(curve)
      ..lineTo(g.x(0), g.y(-80))
      ..lineTo(
          dyn.kind == DynKind.gate && !dyn.hasGateCurve
              ? g.x(dyn.thr)
              : g.x(-80),
          g.y(-80))
      ..close();
    canvas.drawPath(fill, Paint()..color = palette.dynamicsFill);
    canvas.drawPath(
        curve,
        Paint()
          ..color = palette.accent
          ..strokeWidth = 2
          ..style = PaintingStyle.stroke);
    if (held.value case final prop? when g.handles(dyn).contains(prop)) {
      paintGraphNodeGuides(canvas, g.anchor(dyn, prop),
          Rect.fromLTWH(g.left, g.top, g.width, g.height), palette.accent);
    }
    for (final prop in g.handles(dyn)) {
      final p = g.node(dyn, prop);
      final anchor = g.anchor(dyn, prop);
      if ((anchor - p).distance > 1) {
        canvas.drawLine(
            anchor,
            p,
            Paint()
              ..color = palette.scaleTick
              ..strokeWidth = 1);
      }
      paintGraphNode(canvas, palette, p,
          label: switch (prop) {
            'thr' => 'T',
            'ratio' || 'range' => 'R',
            _ => 'G'
          },
          ringColor: palette.accent,
          compact: compact,
          state: held.value == prop
              ? GraphNodeState.held
              : focused == prop
                  ? GraphNodeState.focused
                  : GraphNodeState.rest);
    }
    // No synthetic detector: missing GR also leaves derived OUT unavailable.
    final out = measured
        ? output
        : (reduction == null || level == null
            ? null
            : level! +
                reduction! +
                (dyn.kind == DynKind.comp && dyn.on ? dyn.makeup : 0));
    final values = [level, reduction, out];
    for (var i = 0; i < 3; i++) {
      final x = g.meterX(i);
      final w = g.meterWidth;
      final rect = Rect.fromLTWH(x, g.top, w, g.height);
      canvas.drawRRect(
          RRect.fromRectAndRadius(rect, const Radius.circular(2)),
          Paint()
            ..color = i == 1 ? palette.meterClipBack : palette.meterGreenBack);
      final value = values[i];
      if (value != null && value.isFinite) {
        final n = i == 1
            ? (-value / 20).clamp(0.0, 1.0)
            : ((value + 80) / 80).clamp(0.0, 1.0);
        canvas.drawRect(
            i == 1
                ? Rect.fromLTWH(x, g.top, w, g.height * n)
                : Rect.fromLTWH(x, g.top + g.height * (1 - n), w, g.height * n),
            Paint()..color = i == 1 ? palette.meterReduction : palette.meter);
      }
      text(['IN', 'GR', 'OUT'][i], Offset(x + w / 2, g.top / 2));
      text(
          value == null || !value.isFinite
              ? '-'
              : value.toStringAsFixed(compact ? 0 : 1),
          Offset(x + w / 2, g.labelY),
          color: palette.text);
    }
  }

  @override
  bool shouldRepaint(_DynamicsPainter old) =>
      old.palette != palette ||
      old.dyn != dyn ||
      old.level != level ||
      old.output != output ||
      old.measured != measured ||
      old.reduction != reduction ||
      old.compact != compact ||
      old.held != held ||
      old.focused != focused;
}

class _EqPreviewPainter extends CustomPainter {
  final ConsolePalette palette;
  final ChannelEqVm eq;
  const _EqPreviewPainter(this.eq, this.palette);
  @override
  void paint(Canvas canvas, Size size) {
    canvas.drawRRect(
        RRect.fromRectAndRadius(Offset.zero & size, const Radius.circular(8)),
        Paint()..color = palette.eqBg);
    final zeroY = size.height / 2;
    canvas.drawLine(Offset(0, zeroY), Offset(size.width, zeroY),
        Paint()..color = palette.mutedText.withValues(alpha: .35));
    final response = eqResponseDb(eq);
    if (response.isEmpty) return;
    final curve = Path();
    for (var i = 0; i < response.length; i++) {
      final p = Offset(i / (response.length - 1) * size.width,
          size.height * (.5 - response[i].clamp(-15, 15) / 30));
      if (i == 0) {
        curve.moveTo(p.dx, p.dy);
      } else {
        curve.lineTo(p.dx, p.dy);
      }
    }
    final fill = Path.from(curve)
      ..lineTo(size.width, zeroY)
      ..lineTo(0, zeroY)
      ..close();
    canvas.drawPath(
        fill, Paint()..color = palette.eqPreviewFill.withValues(alpha: .85));
    canvas.drawPath(
        curve,
        Paint()
          ..color = palette.eqPreviewCurve
          ..strokeWidth = 1.6
          ..style = PaintingStyle.stroke);
  }

  @override
  bool shouldRepaint(_EqPreviewPainter old) =>
      old.palette != palette || old.eq != eq;
}
