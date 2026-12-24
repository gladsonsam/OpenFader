part of 'channel.dart';

class _InputAssignments extends StatelessWidget {
  final ChannelStore store;
  final ValueChanged<ChannelFocus> onFocus;
  const _InputAssignments({required this.store, required this.onFocus});

  @override
  Widget build(BuildContext context) {
    const assignmentFont = AppDesign.body;
    final controlGroup = store.dcaCount > 0 &&
            store.dcaGroupLabel(0).toUpperCase().startsWith('DCA')
        ? 'DCA'
        : 'VCA';
    final main = store.mainAssigned;
    final link = store.linkedEditContext('lr_assign');
    final identity =
        (store.connectionEpoch, store.controlAccessEpoch, store.stripKey);
    final target = store.captureNameTarget();
    bool current() => identity ==
        (store.connectionEpoch, store.controlAccessEpoch, store.stripKey);

    // Use the same captured channel and verified observations as Quick Assign.
    // A rejected write must leave the displayed membership unchanged.
    Widget membership(String id, String label, String short, bool? observed,
        ({Object context, bool paired})? scope) {
      final error =
          target == null ? null : store.assignmentEditError(target, id);
      final button = _ProcessingButton(
        fill: true,
        fontSize: assignmentFont,
        label: short,
        semanticsLabel: scope?.paired == true ? '$label, linked pair' : label,
        active: observed == true,
        onTap: target == null || observed == null || error != null
            ? null
            : () async {
                if (!current() || store.linkedEditContext(id) != scope) return;
                final result = await store.assignChannel(
                  target,
                  id,
                  !observed,
                  expected: observed,
                );
                if (!context.mounted || !current() || result.error == null) {
                  return;
                }
                await showConsoleDialog<void>(
                  context,
                  builder: (dialog) => ConsoleDialog(
                    title: '$label · unconfirmed',
                    message: result.error!,
                    actions: [
                      ConsoleButton(
                        label: 'Close',
                        size: ConsoleButtonSize.regular,
                        onPressed: () => Navigator.pop(dialog),
                      ),
                    ],
                  ),
                );
              },
      );
      return error == null ? button : Tooltip(message: error, child: button);
    }

    void toggleMain() {
      if (main != null &&
          current() &&
          store.mainAssigned == main &&
          store.linkedEditContext('lr_assign') == link) {
        store.setMainAssigned(!main);
      }
    }

    final rows = <Widget>[];
    final selected = <String>[];
    if (store.paramApplies('lr_assign')) {
      if (main == true) selected.add('Main');
      rows.add(Row(children: [
        Expanded(
            child: _ProcessingButton(
                fill: true,
                fontSize: assignmentFont,
                label: 'Main',
                semanticsLabel:
                    link?.paired == true ? 'Main, linked inputs' : 'Main',
                active: main == true,
                onTap: main == null ? null : toggleMain)),
        if (link?.paired == true) ...[
          const SizedBox(width: 8),
          const _LinkedEditIcon(),
        ],
      ]));
    }

    void family(
      String title,
      int count,
      String Function(int) id,
      String Function(int) label,
      bool? Function(int) value,
    ) {
      final buttons = <Widget>[];
      final active = <String>[];
      var numbered = true;
      var linked = false;
      for (var g = 0; g < count; g++) {
        final name = label(g);
        final number = '${g + 1}';
        final plain = name == '$title $number' ||
            name == '$title$number' ||
            name == '$title group $number';
        final short = plain ? number : name;
        final observed = value(g);
        if (observed == true) active.add(short);
        numbered &= plain;
        final picker = id(g);
        final scope = store.linkedEditContext(picker);
        linked |= scope?.paired == true;
        buttons.add(membership(picker, name, short, observed, scope));
      }
      if (buttons.isEmpty) return;
      if (active.isNotEmpty) selected.add('$title ${active.join(', ')}');
      rows.add(_AssignmentRow(
          title: title, linked: linked, numbered: numbered, buttons: buttons));
    }

    family('Sub', store.subgroupCount, (g) => 'subgroup:$g',
        (g) => 'Sub ${g + 1}', store.subgroupAssigned);
    family(controlGroup, store.dcaCount, (g) => 'dca${g + 1}_assign',
        store.dcaGroupLabel, store.dcaAssigned);
    family('Mute', store.muteGroupCount, (g) => 'mute_group:$g',
        store.muteGroupLabel, store.muteGroupAssigned);
    final assignments = Theme(
        data: Theme.of(context).copyWith(dividerColor: Colors.transparent),
        child: ExpansionTile(
            // Keep the bool expansion state separate from the enclosing
            // processing scroll view's double scroll offset in PageStorage.
            key: PageStorageKey('input-assignments-${store.stripKey}'),
            minTileHeight: 44,
            dense: true,
            tilePadding: EdgeInsets.zero,
            childrenPadding: const EdgeInsets.only(bottom: AppDesign.spaceSm),
            shape: const Border(),
            title: Semantics(
                button: true,
                label: 'Groups',
                value: selected.join(', '),
                excludeSemantics: true,
                child: Row(children: [
              const ConsoleText('Groups', role: ConsoleTextRole.sectionTitle),
              const SizedBox(width: 8),
              Expanded(
                  child: Text(selected.join(' · '),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      textAlign: TextAlign.right,
                      style: consoleTextStyle(context, ConsoleTextRole.caption).copyWith(color: ConsolePalette.of(context).mutedText))),
            ])),
            children: [
              for (final row in rows)
                Padding(padding: const EdgeInsets.only(top: 8), child: row),
            ]));
    final automix = [
      if (store.paramApplies('automix_group')) _AutomixGroups(store: store),
      if (store.paramApplies('automix_weight'))
        _AutomixWeight(store: store, onFocus: onFocus),
      if (store.paramApplies('automix_weight') && store.automixSwitch != null)
        _AutomixSwitch(
          key: ValueKey((
            store.connectionEpoch,
            store.stripKey,
            store.automixSwitch!.control.id,
          )),
          store: store,
        ),
      // Says nothing without the controls it belongs to.
      if (store.paramApplies('provider:automix_gain') &&
          (store.paramApplies('automix_group') ||
              store.paramApplies('automix_weight')))
        _AutomixGainMeter(store: store, onFocus: onFocus),
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: [
        if (rows.isNotEmpty)
          ConsoleSections(
            children: [
              Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceMd,
                  vertical: AppDesign.spaceXs,
                ),
                child: assignments,
              ),
            ],
          ),
        if (automix.isNotEmpty)
          _InputSection(
            title: 'Automix',
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              spacing: AppDesign.spaceSm,
              children: automix,
            ),
          ),
      ],
    );
  }
}

/// Show numbered memberships under one label. Named groups keep their full
/// title and can wrap onto additional rows without shrinking touch targets.
class _AssignmentRow extends StatelessWidget {
  const _AssignmentRow({
    required this.title,
    required this.linked,
    required this.numbered,
    required this.buttons,
  });
  final String title;
  final bool linked, numbered;
  final List<Widget> buttons;

  @override
  Widget build(BuildContext context) {
    final label = Wrap(
      spacing: 4,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        Text(title,
            style: consoleTextStyle(context, ConsoleTextRole.body).copyWith(color: ConsolePalette.of(context).mutedText)),
        if (linked) const _LinkedEditIcon(),
      ],
    );
    return LayoutBuilder(builder: (context, box) {
      const gap = 6.0;
      final scale = MediaQuery.textScalerOf(context);
      final minWidth = numbered
          ? math.max(AppDesign.touchTarget, scale.scale(14) * 1.4 + 24)
          : 108.0;
      final labelWidth = math.max(58.0, scale.scale(14) * 4.2);
      final inline = box.maxWidth >=
          labelWidth + (minWidth + gap) * buttons.length;
      final space = box.maxWidth - (inline ? labelWidth + gap : 0);
      final count = ((space + gap) / (minWidth + gap))
          .floor()
          .clamp(1, buttons.length);
      final width = (space - (count - 1) * gap) / count;
      final controls = Wrap(spacing: gap, runSpacing: gap, children: [
        for (final button in buttons) SizedBox(width: width, child: button),
      ]);
      if (!inline) {
        return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          label,
          const SizedBox(height: gap),
          controls,
        ]);
      }
      return Row(children: [
        SizedBox(width: labelWidth, child: label),
        const SizedBox(width: gap),
        Expanded(child: controls),
      ]);
    });
  }
}

// A readout follows the same assigned channel. A pending editor or gesture
// also needs the exact linked values that were visible when it opened.
Object _automixTarget(ChannelStore store) => (
      store.connectionEpoch,
      store.controlAccessEpoch,
      store.stripKey,
      store.paramNum('automix_group'),
      jsonEncode(store.paramMetadata('automix_group')),
      jsonEncode(store.paramMetadata('automix_weight')),
    );

Object _automixContext(ChannelStore store, String leaf) =>
    (_automixTarget(store), store.linkedEditContext(leaf));

class _AutomixGroups extends StatefulWidget {
  final ChannelStore store;
  const _AutomixGroups({required this.store});

  @override
  State<_AutomixGroups> createState() => _AutomixGroupsState();
}

class _AutomixGroupsState extends State<_AutomixGroups> {
  bool _expanded = false;

  @override
  Widget build(BuildContext context) {
    final store = widget.store;
    const leaf = 'automix_group';
    final palette = ConsolePalette.of(context);
    final choices = automixGroupChoices(store.paramMetadata(leaf));
    final captured = _automixContext(store, leaf);
    final selected = parameterStepIndex(choices, store.paramNum(leaf));
    final enabled = selected >= 0 && store.supports(leaf);
    final settings = store.automixSettings;
    bool current(DestinationControlVm control) =>
        captured == _automixContext(store, leaf) &&
        control.authority == 'verified' &&
        store.automixSettings.contains(control) &&
        store.destinationControlIsCurrent(control);

    void choose(ParameterChoice choice) {
      if (captured != _automixContext(store, leaf) || !store.supports(leaf)) {
        return;
      }
      store.cmdParam(leaf, choice.value);
    }

    void edit(DestinationControlVm control) {
      if (!current(control)) return;
      showConsoleDialog<void>(context,
          builder: (_) => DestinationControlEditor(
              changes: store,
              accessEpoch: () => store.controlAccessEpoch,
              isCurrent: current,
              apply: store.setDestinationControl,
              control: control));
    }

    // A lit group is switched off with its own key.
    final off = choices
        .where((choice) => choice.label.toLowerCase() == 'off')
        .firstOrNull;
    final label = Wrap(
        spacing: 5,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          Text('Group', style: consoleTextStyle(context, ConsoleTextRole.body).copyWith(color: palette.mutedText)),
          if (store.linkedEditContext(leaf)?.paired == true)
            const _LinkedEditIcon(),
        ]);
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      Wrap(
          alignment: WrapAlignment.spaceBetween,
          crossAxisAlignment: WrapCrossAlignment.center,
          spacing: 6,
          runSpacing: 6,
          children: [
            label,
            Wrap(spacing: AppDesign.spaceSm, runSpacing: AppDesign.spaceSm, children: [
              for (final (index, choice) in choices.indexed)
                if (choice != off) SizedBox(
                    key: ValueKey((captured, index)),
                    width: math.max(AppDesign.touchTarget,
                        AppDesign.spaceXl +
                            MediaQuery.textScalerOf(context)
                                    .scale(AppDesign.controlLabel) *
                                choice.label.length * .75),
                    child: _ProcessingButton(
                        fill: true,
                        fontSize: AppDesign.body,
                        label: choice.label,
                        semanticsLabel: 'Automix ${choice.label}',
                        active: selected == index,
                        choice: true,
                        enabled: enabled,
                        onTap: !enabled
                            ? null
                            : selected != index
                                ? () => choose(choice)
                                : off == null
                                    ? () {}
                                    : () => choose(off))),
              if (settings.isNotEmpty)
                MergeSemantics(child: Semantics(
                    expanded: _expanded,
                    child: ConsoleKey(
                        label: 'Settings',
                        semanticLabel: 'Automix settings',
                        toggle: true,
                        on: _expanded,
                        outlined: true,
                        onPressed: () =>
                            setState(() => _expanded = !_expanded)))),
            ]),
          ]),
      if (_expanded && settings.isNotEmpty) ...[
        const SizedBox(height: 8),
        LayoutBuilder(builder: (context, box) {
          final fit = (box.maxWidth / 128).floor().clamp(1, settings.length);
          final count =
              (settings.length / (settings.length / fit).ceil()).ceil();
          final width =
              (box.maxWidth - AppDesign.spaceSm * (count - 1)) / count;
          return Wrap(spacing: AppDesign.spaceSm, runSpacing: AppDesign.spaceSm, children: [
            for (final control in settings)
              SizedBox(
                  width: width,
                  child: Semantics(
                      button: true,
                      enabled: current(control),
                      child: Material(
                          color: palette.chip,
                          borderRadius: AppDesign.radius,
                          child: InkWell(
                              borderRadius: AppDesign.radius,
                              onTap:
                                  current(control) ? () => edit(control) : null,
                              child: Container(
                                  padding: AppDesign.controlPadding,
                                  constraints: const BoxConstraints(
                                      minHeight: AppDesign.touchTarget),
                                  child: Row(children: [
                                    Expanded(
                                        child: Text(control.label,
                                            style: consoleTextStyle(context, ConsoleTextRole.body).copyWith(color: palette.mutedText))),
                                    Text(control.valueLabel ?? '–',
                                        style: consoleTextStyle(context, ConsoleTextRole.body).copyWith(color: current(control)
                                                ? palette.accent
                                                : palette.mutedText, fontWeight: FontWeight.w600)),
                                  ])))))),
          ]);
        }),
      ],
    ]);
  }
}

class _AutomixWeight extends StatelessWidget {
  final ChannelStore store;
  final ValueChanged<ChannelFocus> onFocus;
  const _AutomixWeight({required this.store, required this.onFocus});

  static const leaf = 'automix_weight';

  @override
  Widget build(BuildContext context) => ListenableBuilder(
        listenable: store.valueChangesOf(leaf),
        builder: (context, _) => _control(),
      );

  Widget _control() {
    final metadata = store.paramMetadata(leaf);
    final display = ParameterNumericDisplay.fromMetadata(metadata);
    final native = _controlRange(store, leaf);
    final step = parameterStep(metadata);
    final live = store.paramNum(leaf);
    final groupKnown = !store.paramApplies('automix_group') ||
        parameterStepIndex(
                automixGroupChoices(store.paramMetadata('automix_group')),
                store.paramNum('automix_group')) >=
            0;
    if (native == null ||
        !groupKnown ||
        live == null ||
        live < native.first ||
        live > native.last ||
        (metadata?['numeric_display'] != null && display == null) ||
        (metadata?['step'] != null && step == null)) {
      return const ConsoleReadoutRow(label: 'Weight', value: '–');
    }

    final captured = _automixContext(store, leaf);
    final target = _automixTarget(store);
    final paired = store.linkedEditContext(leaf)?.paired;
    final low = display?.min ?? native.first;
    final high = display?.max ?? native.last;
    final increment = step == null
        ? null
        : (
            min: low,
            max: high,
            size: (high - low) / ((step.max - step.min) / step.size).round(),
          );
    bool sameTarget() => target == _automixTarget(store);
    bool current() =>
        sameTarget() &&
        store.linkedEditContext(leaf)?.paired == paired &&
        _controlRange(store, leaf) != null;
    double shown(double value) {
      final raw = display?.toDisplay(value) ?? value;
      return increment?.snap(raw) ?? raw;
    }

    final decimals = increment?.decimals ?? (display == null ? 2 : 1);
    final unit = display?.unit ?? metadata?['unit'] as String? ?? '';
    String format(double amount) {
      final formatted = amount.toStringAsFixed(decimals);
      return unit.isEmpty ? formatted : '$formatted $unit';
    }

    String text() {
      final value = store.sentParam(leaf)?.value ?? store.paramNum(leaf);
      if (!current() || value == null) return '—';
      return format(shown(value));
    }

    void apply(double v) {
      if (!current() || !v.isFinite || v < low || v > high) return;
      if (increment != null && increment.resolve(v) == null) return;
      store.cmdParam(leaf, display?.toNative(v) ?? v);
    }

    void focus() => onFocus(ChannelFocus(
          title: 'Automix',
          label: 'Weight',
          valueListenable:
              Listenable.merge([store, store.valueChangesOf(leaf)]),
          matchesTarget: sameTarget,
          editIdentity: () =>
              (_automixContext(store, leaf), store.paramNum(leaf)),
          text: text,
          entryText: () {
            final value = current() ? store.paramNum(leaf) : null;
            return value == null ? '' : shown(value).toStringAsFixed(decimals);
          },
          min: low,
          max: high,
          resolveRange: () => current() ? [low, high] : null,
          resolveChoice: increment?.resolve,
          choiceError: increment == null
              ? '–'
              : 'Use ${increment.size.toStringAsFixed(decimals)} $unit steps',
          apply: apply,
        ));
    final initial = metadata?['default'];
    final reset = numericResetValue(low, high,
        nativeDefault: initial is num &&
                initial.isFinite &&
                initial >= native.first &&
                initial <= native.last
            ? shown(initial.toDouble())
            : null);
    // A linked edit commits once on release to every reviewed input.
    final release = store.linkedEditContext(leaf) != null;
    void commit(double value) {
      if (captured == _automixContext(store, leaf)) {
        apply(increment?.snap(value) ?? value);
      }
    }

    return ConsoleSlider(
          key: ValueKey(captured),
          label: 'Weight',
          headed: true,
          value: shown(store.sentParam(leaf)?.value ?? live),
          sent: store.sentParam(leaf) != null,
          min: low,
          max: high,
          text: text(),
          spoken: (v) => format(increment?.snap(v) ?? v),
          resetValue: reset,
          onFocus: focus,
          onChanged: release ? (_) {} : commit,
          onChangeEnd: release ? commit : null,
        );
  }
}

/// The weight does nothing while its group is off. Without a group of its own
/// here, the channel shows the switch at all times.
class _AutomixSwitch extends StatefulWidget {
  final ChannelStore store;
  const _AutomixSwitch({super.key, required this.store});

  @override
  State<_AutomixSwitch> createState() => _AutomixSwitchState();
}

class _AutomixSwitchState extends State<_AutomixSwitch> {
  bool _sending = false;
  String? _error;

  Future<void> _set(DestinationControlVm control, bool on) async {
    setState(() {
      _sending = true;
      _error = null;
    });
    String? error;
    try {
      error = await widget.store.setDestinationControl(control, on ? 1 : 0);
    } catch (failure) {
      error = 'Could not change the automix group. ${plainError(failure)}';
    }
    if (!mounted) return;
    setState(() {
      _sending = false;
      _error = error;
    });
  }

  @override
  Widget build(BuildContext context) {
    final store = widget.store;
    final group = store.automixSwitch;
    if (group == null) return const SizedBox.shrink();
    final control = group.control;
    final name = 'Automix ${group.label}';
    final open = !_sending && store.destinationControlIsCurrent(control);
    final off = control.authority == 'verified' && control.value == 0;
    final own = !store.paramApplies('automix_group');
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceXs,
      children: [
        if (own)
          ConsoleSwitchRow(
            label: name,
            value: control.value == 1,
            onChanged: open && control.value != null
                ? (_) => _set(control, control.value != 1)
                : null,
          ),
        if (off)
          Row(
            spacing: AppDesign.spaceSm,
            children: [
              Expanded(
                child: ConsoleText(
                  '$name is off, so the weight does nothing.',
                  role: ConsoleTextRole.caption,
                  tone: ConsoleTextTone.muted,
                ),
              ),
              if (!own)
                ConsoleKey(
                  label: 'Turn on',
                  semanticLabel: 'Turn on $name',
                  outlined: true,
                  onPressed: open ? () => _set(control, true) : null,
                ),
            ],
          ),
        ConsoleFeedback(message: _error),
      ],
    );
  }
}

List<double>? _sendControlRange(
    ChannelStore store, int slot, String param, double min, double max) {
  final range = _controlRange(store, 'send${slot}_$param');
  if (range == null || store.sendParamNote(slot, param).value == null) {
    return null;
  }
  final low = range.first.clamp(min, max);
  final high = range.last.clamp(min, max);
  return low < high ? [low, high] : null;
}

List<double>? _sendLevelRange(ChannelStore store, int slot) {
  final range = _controlRange(store, 'send${slot}_level');
  return range == null ||
          dbToPos(range.first) >= dbToPos(range.last) ||
          store.faderEntryRange == null ||
          store.sendParamNote(slot, 'level').value?.isFinite != true
      ? null
      : range;
}

class _ProcessingSend extends StatefulWidget {
  final ChannelStore store;
  final ChannelSendVm send;
  final ValueChanged<ChannelFocus> onFocus;
  const _ProcessingSend(
      {required this.store,
      required this.send,
      required this.onFocus});

  @override
  State<_ProcessingSend> createState() => _ProcessingSendState();
}

class _ProcessingSendState extends State<_ProcessingSend> {
  // A popup can outlive an unrelated rebuild. Keep its reviewed values
  // until a selection is made, including the send level on its own notifier.
  Object? _tapAtOpen;

  @override
  Widget build(BuildContext context) {
    final store = widget.store;
    final send = widget.send;
    final onFocus = widget.onFocus;
    final epoch = store.connectionEpoch;
    final accessEpoch = store.controlAccessEpoch;
    final stripKey = store.stripKey;
    final levelField = 'send${send.slot}_level';
    final panField = 'send${send.slot}_pan';
    final tapField = 'send${send.slot}_tap';
    final groupField = 'send${send.slot}_grpon';
    final linked = store.linkedEditContext(levelField)?.paired == true;
    final group =
        send.grpon == null ? null : store.linkedEditContext(groupField);
    final canAssign = send.grpon != null && store.supports(groupField);
    final gesture = store.sendGestureContext(send.slot);
    final rowKey =
        (epoch, accessEpoch, stripKey, send.slot, send.destName, linked, gesture);
    bool current() =>
        store.connectionEpoch == epoch &&
        store.controlAccessEpoch == accessEpoch &&
        store.stripKey == stripKey &&
        store.sendGestureContext(send.slot) == gesture;
    Object entryContext(String leaf) =>
        (store.paramNum(leaf), store.linkedEditContext(leaf));
    Object tapContext() =>
        (rowKey, entryContext(tapField), entryContext(levelField));
    void assignGroup() {
      if (!current() ||
          !store.supports(groupField) ||
          store.linkedEditContext(groupField) != group ||
          store.paramBool(groupField) != send.grpon) {
        return;
      }
      store.cmdParam(groupField, !send.grpon!);
    }

    final detents = store.paramMetadata(levelField)?['detents'] != null;
    final assignment = send.grpon == null
        ? null
        : Semantics(
            label: '${send.destName} group assignment'
                '${group?.paired == true ? ', linked inputs' : ''}',
            child: _PowerKey(
                label: '${send.destName} group',
                on: send.grpon!,
                onTap: canAssign ? assignGroup : null));
    final mute = send.canMute
        ? ConsoleKey(
            label: 'M',
            toggle: true,
            on: send.muted,
            tone: ConsoleKeyTone.mute,
            width: AppDesign.touchTarget,
            horizontalPadding: 0,
            semanticLabel: '${send.destName} mute',
            onPressed: () {
              if (current()) store.setSendMute(send.slot, !send.muted);
            })
        : null;
    final position = send.tapOptions.isEmpty || !store.paramApplies(tapField)
        ? null
        : Opacity(
            opacity: store.supports(tapField) ? 1 : .45,
            child: _ParameterChoices(
              store: store,
              leaf: tapField,
              label: '${send.destName} position',
              fallback: send.tap == null ? '…' : '–',
              valueOnly: true,
              onOpened: () => _tapAtOpen = tapContext(),
              onChanged: (value) {
                final before = _tapAtOpen;
                _tapAtOpen = null;
                if (current() && before == tapContext()) {
                  store.setSendTap(send.slot, value.toInt());
                }
              },
            ),
          );
    String levelNumber(double value) =>
        value.toStringAsFixed(detents && (value * 10) % 1 != 0 ? 2 : 1);
    String levelText(double value, double floor) => value <= floor
        ? '-∞ dB'
        : '${value > 0 ? '+' : ''}${levelNumber(value)} dB';
    final choices = send.destinationControls
        .where((control) => control.choices.isNotEmpty)
        .toList();
    final selectors = [
      for (final control in choices)
        _SendDestinationChoice(
          key: ValueKey((
            store.connectionEpoch,
            store.controlAccessEpoch,
            store.stripKey,
            control.target,
            control.surface,
            control.id,
          )),
          store: store,
          control: control,
        ),
    ];
    // Keep useful fader travel before placing selectors on the same row.
    final minInlineWidth = AppDesign.inlineLabelWidth + AppDesign.spaceSm +
        AppDesign.touchTarget * 6 +
        choices.length * (AppDesign.compactSelectMaxWidth + AppDesign.spaceSm);
    // The keys at the end of the row.
    Widget? ends(bool inlineSelectors) =>
        !inlineSelectors && position == null && mute == null && !linked
            ? null
            : Row(mainAxisSize: MainAxisSize.min,
                spacing: AppDesign.spaceSm, children: [
                if (inlineSelectors) ...selectors,
                ?position,
                if (mute != null) mute else if (linked) const _LinkedEditIcon(),
              ]);
    // The same room without the keys, so that pan and level end in line.
    Widget? endsRoom(bool inlineSelectors) => switch (ends(inlineSelectors)) {
          final keys? => Visibility(
              visible: false,
              maintainState: true,
              maintainAnimation: true,
              maintainSize: true,
              child: keys),
          null => null,
        };
    Widget content(bool inlineSelectors) => Column(
        crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      ValueListenableBuilder<double?>(
          valueListenable: store.sendParamNote(send.slot, 'level'),
          builder: (context, db, _) {
            final note = store.sendParamNote(send.slot, 'level');
            final range = _sendLevelRange(store, send.slot);
            // The normalized slider retains the shared fader law. Entry uses
            // native engineering dB, including values below the visual floor.
            if (db == null &&
                send.inactiveMode == null &&
                store.supports(levelField)) {
              // The level is on its way. The row is as tall as with it.
              return ConsoleSlider(
                  label: send.destName,
                  semanticLabel: 'Send to ${send.destName}',
                  headed: true,
                  oneLine: true,
                  enabled: false,
                  value: 0,
                  min: 0,
                  max: 1,
                  text: '–',
                  onChanged: (_) {},
                  trailing: ends(inlineSelectors));
            }
            if (db == null || range == null) {
              final disabled =
                  consoleTextStyle(context, ConsoleTextRole.body).copyWith(color: ConsolePalette.of(context).mutedText);
              final tapEnabled = position != null && store.supports(tapField);
              return ConstrainedBox(
                  constraints: const BoxConstraints(minHeight: 44),
                  child: Row(children: [
                    Expanded(child: Text(send.destName, style: disabled)),
                    const SizedBox(width: 8),
                    if (tapEnabled)
                      Flexible(child: position)
                    else
                      Expanded(
                          child: Text(send.inactiveMode ?? '–',
                              textAlign: TextAlign.end, style: disabled)),
                    ?assignment,
                    if (mute != null) ...[const SizedBox(width: AppDesign.spaceSm), mute],
                  ]));
            }
            final minDb = range.first;
            final maxDb = range.last;
            List<double>? liveRange() => current()
                ? _sendLevelRange(store, send.slot)
                : null;
            void focusSend() => onFocus(ChannelFocus(
                title: 'Sends',
                label: send.destName,
                fullLabel: 'Send to ${send.destName}',
                matchesTarget: current,
                valueListenable: Listenable.merge([store, note]),
                editIdentity: () => entryContext(levelField),
                text: () {
                  final live = store.sendParamNote(send.slot, 'level').value;
                  return live == null
                      ? '–'
                      : levelText(live, minDb.toDouble());
                },
                entryText: () {
                  final live = store.sendParamNote(send.slot, 'level').value;
                  return live == null ? '–' : levelNumber(live);
                },
                min: minDb,
                max: maxDb,
                resolveRange: liveRange,
                resolveChoice: (v) =>
                    parameterDetent(store.paramMetadata(levelField), v),
                choiceError: 'Outside send range',
                apply: (v) {
                  final live = liveRange();
                  if (live == null || !v.isFinite) return;
                  store.cmdParam(levelField, v.clamp(live.first, live.last));
                }));

            return ConsoleSlider(
                key: ValueKey((rowKey, levelField)),
                label: send.destName,
                semanticLabel: 'Send to ${send.destName}',
                headed: true,
                oneLine: true,
                value: dbToPos(db),
                resetEnabled: canResetLevelToUnity(db,
                    muted: send.muted, min: minDb, max: maxDb),
                resetValue: dbToPos(0),
                min: dbToPos(minDb.toDouble()),
                max: dbToPos(maxDb.toDouble()),
                onFocus: focusSend,
                text: levelText(db, minDb),
                spoken: (v) => levelText(posToDb(v), minDb),
                onChanged: (v) {
                  if (!current()) return;
                  store.setSendLevel(send.slot, v);
                  focusSend();
                },
                trailing: ends(inlineSelectors));
          }),
      if (!inlineSelectors && selectors.isNotEmpty)
        Padding(
          padding: const EdgeInsets.only(top: AppDesign.spaceXs),
          child: Align(
            alignment: Alignment.centerRight,
            child: Wrap(
              spacing: AppDesign.spaceSm,
              runSpacing: AppDesign.spaceXs,
              children: selectors,
            ),
          ),
        ),
      if (store.supports(panField))
        ValueListenableBuilder<double?>(
            valueListenable: store.sendParamNote(send.slot, 'pan'),
            builder: (context, value, _) {
              if (value == null) return const SizedBox.shrink();
              final pan = value.clamp(-100, 100) / 100;
              final note = store.sendParamNote(send.slot, 'pan');
              final range =
                  _sendControlRange(store, send.slot, 'pan', -100, 100);
              if (range == null) return const SizedBox.shrink();
              final minPan = range.first;
              final maxPan = range.last;
              List<double>? liveRange() => current()
                  ? _sendControlRange(store, send.slot, 'pan', -100, 100)
                  : null;
              void focusPan() => onFocus(ChannelFocus(
                  title: 'Sends',
                  label: '${send.destName} pan (−100 L / +100 R)',
                  fullLabel: 'Pan to ${send.destName}',
                  compactLabel: 'Pan',
                  matchesTarget: current,
                  valueListenable: Listenable.merge([store, note]),
                  editIdentity: () => entryContext(panField),
                  text: () {
                    final live = store.sendParamNote(send.slot, 'pan').value;
                    return live == null ? '–' : panText(live / 100);
                  },
                  entryText: () {
                    final live = store.sendParamNote(send.slot, 'pan').value;
                    return live == null ? '–' : live.toStringAsFixed(0);
                  },
                  min: minPan,
                  max: maxPan,
                  resolveRange: liveRange,
                  resolveChoice: (v) =>
                      parameterDetent(store.paramMetadata(panField), v),
                  choiceError: 'Outside pan range',
                  apply: (v) {
                    final live = liveRange();
                    if (live == null || !v.isFinite) return;
                    store.setSendPan(
                        send.slot, v.clamp(live.first, live.last) / 100);
                  }));

              return ConsoleSlider(
                      key: ValueKey((rowKey, panField)),
                      label: 'Pan',
                      semanticLabel: '${send.destName} pan',
                      value: pan,
                      min: minPan / 100,
                      max: maxPan / 100,
                      text: panText(pan),
                      spoken: panText,
                      headed: true,
                      oneLine: true,
                      trailing: endsRoom(inlineSelectors),
                      onFocus: focusPan,
                      onChanged: (v) {
                        if (!current()) return;
                        store.setSendPan(send.slot, v);
                        focusPan();
                      });
            }),
      if (assignment != null && _sendLevelRange(store, send.slot) != null)
        Row(children: [
          Expanded(
              child: Text('Group',
                  style: consoleTextStyle(context, ConsoleTextRole.body).copyWith(color: ConsolePalette.of(context).mutedText))),
          assignment,
        ]),
      if (store.supports('send${send.slot}_pre'))
        Padding(
            padding: const EdgeInsets.only(top: AppDesign.spaceSm),
            child: _ProcessingButton(
                label: store.paramBool('send${send.slot}_pre') == true
                    ? 'Pre-fader'
                    : 'Post-fader',
                semanticsLabel: '${send.destName} send position',
                onTap: () {
                  if (!current() || !store.supports('send${send.slot}_pre')) {
                    return;
                  }
                  final value = store.paramBool('send${send.slot}_pre');
                  if (value != null) {
                    store.cmdParam('send${send.slot}_pre', !value);
                  }
                })),
      for (final control in send.destinationControls.where((c) => c.choices.isEmpty))
        Padding(
            padding: const EdgeInsets.only(top: AppDesign.spaceSm),
            child: _ProcessingButton(
                label:
                    '${control.label}: ${control.valueLabel ?? '–'}'
                    '${control.authority == 'accepted' ? ' (unconfirmed)' : ''}',
                detail: 'All inputs feeding ${control.destinationName}',
                semanticsLabel: '${control.destinationName} ${control.label}, '
                    '${control.valueLabel ?? 'unavailable'}, shared by all inputs',
                fontSize: AppDesign.caption,
                onTap: store.destinationControlIsCurrent(control)
                    ? () => showConsoleDialog<void>(
                        context,
                        barrierDismissible: false,
                        builder: (_) => DestinationControlEditor(
                            accessEpoch: () => store.controlAccessEpoch,
                            changes: store,
                            isCurrent: store.destinationControlIsCurrent,
                            apply: store.setDestinationControl,
                            control: control))
                    : null)),
    ]);
    return LayoutBuilder(builder: (context, box) =>
        content(box.maxWidth >= minInlineWidth));
  }
}

/// Provider-owned destination choices keep their shared scope and guarded writes.
class _SendDestinationChoice extends StatefulWidget {
  const _SendDestinationChoice({
    super.key,
    required this.store,
    required this.control,
  });
  final ChannelStore store;
  final DestinationControlVm control;

  @override
  State<_SendDestinationChoice> createState() => _SendDestinationChoiceState();
}

class _SendDestinationChoiceState extends State<_SendDestinationChoice> {
  bool _sending = false;
  String? _error;

  @override
  Widget build(BuildContext context) {
    final store = widget.store;
    final control = widget.control;
    final sameStrip = _sameStrip(store);
    final editable = store.destinationControlIsCurrent(control);
    final valueLabel = control.valueLabel ?? '–';
    final status = _sending
        ? 'Sending…'
        : control.authority == 'accepted'
        ? '$valueLabel (unconfirmed)'
        : valueLabel;
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.end,
      children: [
        MergeSemantics(child: Semantics(
          hint: 'Shared by all inputs feeding this destination',
          child: ConsoleSelect<double>(
            key: ValueKey(control),
            label:
                '${control.label}, ${control.destinationName}. Affects all inputs feeding this destination.',
            value: control.value ?? double.nan,
            displayLabel: status,
            maxWidth: AppDesign.compactSelectMaxWidth,
            options: [
              for (final choice in control.choices)
                (choice.value, choice.label),
            ],
            onChanged: !editable || _sending
                ? null
                : (value) async {
                    if (!sameStrip() ||
                        !store.destinationControlIsCurrent(control)) {
                      if (mounted) {
                        setState(() => _error = 'Setting changed. Reopen the menu.');
                      }
                      return;
                    }
                    if (value == control.value) return;
                    setState(() {
                      _sending = true;
                      _error = null;
                    });
                    String? error;
                    try {
                      error = await store.setDestinationControl(control, value);
                    } catch (failure) {
                      error = 'Could not change ${control.label}. ${plainError(failure)}';
                    }
                    if (mounted) {
                      setState(() {
                        _sending = false;
                        _error = error;
                      });
                    }
                  },
          ),
        )),
        ConsoleFeedback(message: _error),
      ],
    );
  }
}

class _AutomixGainMeter extends StatelessWidget {
  final ChannelStore store;
  final ValueChanged<ChannelFocus> onFocus;
  const _AutomixGainMeter({required this.store, required this.onFocus});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final key = store.stripKey;
    final epoch = store.connectionEpoch;
    final metadata = store.paramMetadata('provider:automix_gain');
    final bounds = parameterRange(metadata);
    final unit = metadata?['unit'] as String? ?? '';
    bool valid(double? value) =>
        store.automixGainState == AutomixGainState.metering &&
        bounds != null &&
        value != null &&
        value.isFinite &&
        value >= bounds.first &&
        value <= bounds.last;

    String readout() {
      if (store.stripKey != key || store.connectionEpoch != epoch) {
        return 'Reopen control';
      }
      switch (store.automixGainState) {
        case AutomixGainState.unavailable:
          return '–';
        case AutomixGainState.off:
          return 'Off';
        case AutomixGainState.disabled:
          return 'Group disabled';
        case AutomixGainState.metering:
          final value = store.automixGain.value;
          if (value == null || !valid(value)) return '–';
          final rounded = value.abs() < .05 ? 0.0 : value;
          return '${rounded.toStringAsFixed(1)}${unit.isEmpty ? '' : ' $unit'}';
      }
    }

    void focus() => onFocus(ChannelFocus(
          title: 'Automix',
          label: 'Gain',
          text: readout,
          valueListenable: Listenable.merge([store, store.automixGain]),
          min: 0,
          max: 0,
          resolveRange: () => null,
          apply: (_) {},
        ));
    return RepaintBoundary(child: ValueListenableBuilder<double?>(
      valueListenable: store.automixGain,
      builder: (context, value, _) {
        final text = readout();
        final level = bounds == null || value == null || !valid(value)
            ? null
            : unit == 'dB'
                ? math.pow(10, value / 20).toDouble().clamp(0.0, 1.0)
                : (value - bounds.first) / (bounds.last - bounds.first);
        return Semantics(
            label: 'Automix gain',
            value: text,
            button: true,
            excludeSemantics: true,
            onTap: focus,
            child: InkWell(
                onTap: focus,
                child: ConstrainedBox(
                    constraints:
                        const BoxConstraints(minHeight: AppDesign.touchTarget),
                    child: Row(children: [
                      Text('Gain now',
                          style: consoleTextStyle(context, ConsoleTextRole.body).copyWith(color: palette.mutedText)),
                      const SizedBox(width: 12),
                      Expanded(
                          child: level == null
                              ? const SizedBox.shrink()
                              : LinearProgressIndicator(
                                  minHeight: 8,
                                  value: level,
                                  backgroundColor: palette.well,
                                  color: palette.accent)),
                      const SizedBox(width: 12),
                      Text(text,
                          style: consoleTextStyle(context, ConsoleTextRole.body).copyWith(color: level == null
                                  ? palette.mutedText
                                  : palette.text)),
                    ]))));
      },
    ));
  }
}
