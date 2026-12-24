part of 'channel.dart';

/// What the rows of the Input page open.
enum _InputPart { source, insert, delay, groups, automix, taps }

class _InputTab extends StatelessWidget {
  final ChannelStore store;
  final ValueChanged<ChannelFocus> onFocus;

  /// Only this part, for a panel over the page.
  final _InputPart? part;
  const _InputTab({required this.store, required this.onFocus, this.part});

  void _open(BuildContext context, String title, _InputPart part) => _openPart(
    context,
    store,
    title: title,
    onFocus: onFocus,
    parts: (_, onFocus) => [
      _InputTab(store: store, onFocus: onFocus, part: part),
    ],
  );

  /// The inputs of the only patch, without a panel in between.
  Future<void> _pickSource(
    BuildContext anchor,
    ChannelInputSourceVm patch,
  ) async {
    final same = _sameStrip(store);
    final choice = await showAnchoredMenu<ChannelInputSourceChoice>(anchor, [
      for (final choice in patch.choices)
        CheckedPopupMenuItem(
          value: choice,
          checked: choice.selected,
          child: Text(choice.label),
        ),
    ]);
    if (choice != null && anchor.mounted && same()) {
      store.setInputSource(patch, choice);
    }
  }

  Future<void> _matchGain(
      BuildContext context, ChannelPreampScopeVm reviewed) async {
    final strip = store.stripKey;
    bool current() {
      final live = store.preampScope;
      return live != null && live.editable && live.context == reviewed.context &&
          live.gain == reviewed.gain && store.stripKey == strip &&
          store.supports('gain');
    }

    if (!current()) return;
    // Several inputs can already agree. Offer each observed level once.
    final sources = <double, List<String>>{};
    for (final row in reviewed.gainMatch) {
      (sources[row.gain] ??= []).add(row.source);
    }
    if (sources.length < 2) return;
    double? chosen;
    final result = await showConsoleDialog<double>(
      context,
      builder: (dialog) => StatefulBuilder(
        builder: (context, setChoice) => ListenableBuilder(
          listenable: store,
          builder: (context, _) {
            final p = ConsolePalette.of(context);
            final valid = current();
            return ConsoleDialog(
              title: 'Match gain',
              content: valid
                  ? Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        ConsoleText(
                          reviewed.consumers.join(' · '),
                          role: ConsoleTextRole.body,
                          tone: ConsoleTextTone.muted,
                        ),
                        const SizedBox(height: AppDesign.spaceMd),
                        for (final row in sources.entries)
                          Padding(
                            padding: const EdgeInsets.only(bottom: AppDesign.spaceSm),
                            child: Semantics(
                              selected: chosen == row.key,
                              button: true,
                              child: InkWell(
                                onTap: () => setChoice(() => chosen = row.key),
                                child: Container(
                                  constraints: const BoxConstraints(
                                    minHeight: AppDesign.touchTarget,
                                  ),
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: AppDesign.spaceSm,
                                  ),
                                  decoration: BoxDecoration(
                                    color: row.key == chosen
                                        ? p.processingSelected
                                        : p.well,
                                    borderRadius: AppDesign.radius,
                                  ),
                                  child: Row(
                                    children: [
                                      Icon(
                                        chosen == row.key
                                            ? Icons.radio_button_checked
                                            : Icons.radio_button_unchecked,
                                        size: 19,
                                        color: row.key == chosen
                                            ? p.accent
                                            : p.text,
                                      ),
                                      const SizedBox(width: AppDesign.spaceSm),
                                      Expanded(
                                        child: ConsoleText(
                                          row.value.join(', '),
                                          role: ConsoleTextRole.controlLabel,
                                        ),
                                      ),
                                      const SizedBox(width: AppDesign.spaceSm),
                                      ConsoleText(
                                        _gainDb(row.key),
                                        role: ConsoleTextRole.controlLabel,
                                      ),
                                    ],
                                  ),
                                ),
                              ),
                            ),
                          ),
                      ],
                    )
                  : const ConsoleText(
                      'Gain changed. Review again.',
                      role: ConsoleTextRole.body,
                    ),
              actions: consoleDialogActions(
                dialog,
                confirmLabel: chosen == null
                    ? 'Apply'
                    : 'Match ${_gainDb(chosen!)}',
                onConfirm: valid && chosen != null
                    ? () => Navigator.pop(dialog, chosen)
                    : null,
              ),
            );
          },
        ),
      ),
    );
    if (result != null && context.mounted && current()) {
      store.matchPreampGain(reviewed, result);
    }
  }

  static String _gainDb(double gain) =>
      '${double.parse(gain.toStringAsPrecision(7))} dB';

  Future<void> _confirmPhantom(BuildContext context) async {
    final current = store.paramBool('phantom');
    if (!store.supports('phantom') || current == null) return;
    final sameStrip = _sameStrip(store);
    final name = store.displayName;
    final scope = store.preampScope;
    Object sourceContext() =>
        (_sourceContext(store), store.preampScope?.context);
    final target = sourceContext();
    bool targetCurrent() =>
        sameStrip() &&
        sourceContext() == target &&
        store.supports('phantom') &&
        store.paramBool('phantom') == current;
    final confirmed = await showConsoleDialog<bool>(
      context,
      builder: (dialogContext) => ListenableBuilder(
        listenable: store,
        builder: (context, _) {
          return ConsoleDialog(
            title: current ? 'Turn off 48V?' : 'Turn on 48V?',
            content: ConsoleText(
              !targetCurrent()
                  ? 'The channel, source, or connection changed. Reopen this confirmation.'
                  : scope != null
                      ? '${scope.source} · ${scope.consumers.join(', ')}'
                      : '${current ? 'Disable' : 'Enable'} phantom power for $name?',
              role: ConsoleTextRole.controlLabel,
              tone: ConsoleTextTone.muted,
            ),
            actions: consoleDialogActions(
              dialogContext,
              confirmLabel: current ? 'Turn off' : 'Turn on',
              onConfirm: targetCurrent()
                  ? () => Navigator.pop(dialogContext, true)
                  : null,
            ),
          );
        },
      ),
    );
    if (confirmed == true && context.mounted && targetCurrent()) {
      store.togglePhantom();
    }
  }

  Future<void> _editSourceMode(BuildContext context) async {
    final snapshot = store.sourceMode;
    if (snapshot == null || !snapshot.editable) return;
    var selected = snapshot.mode;
    bool current() =>
        store.sourceMode?.context == snapshot.context &&
        store.sourceMode?.editable == true;
    final result = await showConsoleDialog<int>(
      context,
      builder: (dialogContext) => StatefulBuilder(
        builder: (context, setLocalState) => ListenableBuilder(
          listenable: store,
          builder: (context, _) {
            return ConsoleDialog(
              title: 'Source mode',
              content: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  ConsoleText(
                    current()
                        ? '${snapshot.sourceLabel} is shared. This changes its mode for every channel using that source.'
                        : 'The source, mode, or connection changed. Reopen this control.',
                    role: ConsoleTextRole.controlLabel,
                    tone: ConsoleTextTone.muted,
                  ),
                  const SizedBox(height: 12),
                  for (final choice in snapshot.choices)
                    Padding(
                      padding: const EdgeInsets.only(bottom: AppDesign.spaceSm),
                      child: _ProcessingButton(
                        label: choice.label,
                        active: selected == choice.value,
                        choice: true,
                        onTap: current()
                            ? () => setLocalState(() => selected = choice.value)
                            : null,
                      ),
                    ),
                ],
              ),
              actions: consoleDialogActions(
                dialogContext,
                confirmLabel: 'Apply',
                onConfirm: current() && selected != snapshot.mode
                    ? () => Navigator.pop(dialogContext, selected)
                    : null,
              ),
            );
          },
        ),
      ),
    );
    if (result != null && context.mounted && current()) {
      store.setSourceMode(snapshot, result);
    }
  }

  Future<void> _editSourceName(BuildContext context) async {
    final snapshot = store.sourceSettings;
    if (snapshot == null || !snapshot.editable) return;
    final name = await showConsoleTextInput(
      context,
      title: 'Name of ${snapshot.sourceLabel}',
      fieldLabel: 'Source name',
      confirmLabel: 'Apply',
      initialValue: snapshot.name ?? '',
      validate: (value) =>
          utf8.encode(value).length > 16 ? 'Use at most 16 characters' : null,
    );
    if (name != null && name != snapshot.name && context.mounted) {
      store.setSourceName(snapshot, name);
    }
  }

  Future<void> _editSources(BuildContext context) async {
    final current = _sameStrip(store);
    await showAnchoredPopover<void>(label: 'Input sources', 
      context,
      (popupContext) => ListenableBuilder(
        listenable: store,
        builder: (context, _) {
          final valid = current();
          final patches = valid
              ? store.inputSourcePatches
              : <ChannelInputSourceVm>[];
          return SingleChildScrollView(
            primary: false,
            padding: AppDesign.panelPadding,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                for (final patch in patches) ...[
                  Row(
                    children: [
                      if (patch.bankLabel != null) ...[
                        ConsoleText(
                          patch.bankLabel!,
                          role: ConsoleTextRole.controlLabel,
                        ),
                        const SizedBox(width: AppDesign.spaceSm),
                      ],
                      Expanded(
                        // The reason comes on a tap, so that nothing under it moves.
                        child: ConsoleReasonTap(
                            reason: patch.unavailableReason,
                            child: ConsoleSelect<
                              (ChannelInputSourceVm, ChannelInputSourceChoice)?
                            >(
                              expand: true,
                              label: patch.bankLabel == null
                                  ? 'Input source'
                                  : 'Patch ${patch.bankLabel}',
                              value:
                                  patch.choices.any((choice) => choice.selected)
                                  ? (
                                      patch,
                                      patch.choices.firstWhere(
                                        (choice) => choice.selected,
                                      ),
                                    )
                                  : null,
                              displayLabel: patch.label,
                              options: [
                                for (final choice in patch.choices)
                                  ((patch, choice), choice.label),
                              ],
                              onChanged: patch.editable && valid
                                  ? (selection) {
                                      // The menu carries its original bank guard,
                                      // even when peer updates rebuild this row.
                                      if (current() && selection != null) {
                                        store.setInputSource(
                                          selection.$1,
                                          selection.$2,
                                        );
                                      }
                                    }
                                  : null,
                            )),
                      ),
                    ],
                  ),
                  const SizedBox(height: AppDesign.spaceSm),
                ],
                if (!valid)
                  const ConsoleText(
                    'The channel or connection changed. Reopen this control.',
                    role: ConsoleTextRole.body,
                  ),
                if (valid && patches.isEmpty)
                  ConsoleText(store.source.srcName, role: ConsoleTextRole.body),
              ],
            ),
          );
        },
      ),
    );
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) => _page(
      context,
      // Two columns only where both still hold their controls.
      wide:
          MediaQuery.sizeOf(context).width >= AppDesign.phoneBreakpoint &&
          box.maxWidth >= AppDesign.touchTarget * 10,
    ),
  );

  Widget _page(BuildContext context, {required bool wide}) {
    final src = store.source;
    final sameSourceStrip = _sameStrip(store);
    Widget sourceKeyControl(int index, String label) => SizedBox(
      width: AppDesign.touchTarget,
      child: ConsoleKey(
        label: label,
        semanticLabel: 'Activate source $label',
        toggle: true,
        on: src.selected == index,
        outlined: true,
        expand: true,
        unavailableReason: 'Source selection is unavailable on this device.',
        onPressed: store.supports('source_select') && src.selected != null
            ? () {
                final current = store.source;
                if (sameSourceStrip() &&
                    current.sourceA == src.sourceA &&
                    current.sourceB == src.sourceB &&
                    current.selected == src.selected &&
                    current.selected != index &&
                    store.supports('source_select')) {
                  store.setSourceSelected(index);
                }
              }
            : null,
      ),
    );
    final pre = store.preamp;
    final polarity = store.inputStageContext('polarity');
    void invert() {
      if (polarity == store.inputStageContext('polarity') &&
          store.preamp.invert == pre.invert) {
        store.toggleInvert();
      }
    }

    final preampScope = store.preampScope;
    final phantom = _inputPhantomReading(store);
    final phantomReason = store.localAccessMessage('phantom') ??
        (store.preampPhantomAvailable == false
            ? preampScope?.linked == true
                ? '48V read-only on linked inputs'
                : store.preampPhantomReason ??
                    '48V unavailable for this source'
            : null);
    // Only what this source has. 48 V that is on always shows.
    final hasGain =
        store.paramApplies('gain') && store.preampGainAvailable != false;
    final hasPhantom = store.paramApplies('phantom') &&
        (store.preampPhantomAvailable != false || phantom == true);
    final reading =
        store.capabilitiesReady &&
        store.paramMetadata('gain')?['available'] == false &&
        store.preampGainAvailable == null;
    final trimLabel = store.paramMetadata('trim')?['label'];
    final pair = preampScope?.gainPair;
    final gainLabel = pair != null
        ? 'Gain · ${preampScope!.source} + $pair'
        : (preampScope?.consumers.length ?? 0) > 1
            ? 'Gain · ${preampScope!.consumers.length} channels'
            : 'Gain';
    final hasReturnTrim = store.paramApplies('provider:return_trim');
    final choosesSource =
        store.inputSource != null ||
        const [
          'source',
          'source_a',
          'usbreturn',
          'provider:source_auto',
        ].any(store.paramApplies);
    final hasInputMode = store.paramApplies('provider:input_mode');
    final hasPreamp = hasGain || hasPhantom || const [
      'trim',
      'polarity',
      'provider:input_balance',
      'provider:width',
    ].any(store.paramApplies);
    final hasInsert =
        store.inputInserts.isNotEmpty ||
        const [
          'insert_on',
          'insert_sel',
          'provider:insert_position',
          'provider:post_insert_on',
        ].any(store.paramApplies);
    final twoInserts = store.paramApplies('provider:post_insert_on');
    Widget onOffRow(String leaf, String label) => ConsoleSwitchRow(
      label: label,
      value: store.paramBool(leaf) == true,
      onChanged: store.supports(leaf)
          ? (_) => store.cmdParam(leaf, store.paramBool(leaf) != true)
          : null,
    );

    // A name where there is nothing to choose, as high as the key.
    Widget sourceAssignments() => store.inputSourcePatches.isEmpty
        ? SizedBox(
            height: AppDesign.touchTarget,
            child: Align(
              alignment: Alignment.centerRight,
              child: ConsoleText(
                src.srcName,
                role: ConsoleTextRole.controlLabel,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
          )
        : Builder(
            builder: (anchor) => _ValueKey(
              label: 'Source assignments',
              value: src.srcName,
              onTap: () => _editSources(anchor),
            ),
          );

    Widget sourceControls(BuildContext context) => Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (store.paramApplies('source_select'))
          LayoutBuilder(
            builder: (context, constraints) {
              final keys = [
                for (final (index, name) in const [(0, 'A'), (1, 'B')])
                  sourceKeyControl(index, name),
              ];
              final room =
                  AppDesign.inlineLabelWidth +
                  AppDesign.touchTarget * 5 +
                  AppDesign.spaceSm * 3;
              if (constraints.maxWidth >= room) {
                return _ValueRow(
                  label: 'Active',
                  child: Row(
                    spacing: AppDesign.spaceSm,
                    children: [...keys, Expanded(child: sourceAssignments())],
                  ),
                );
              }
              return Column(
                spacing: AppDesign.spaceXs,
                children: [
                  _ValueRow(
                    label: 'Active',
                    child: Row(
                      spacing: AppDesign.spaceSm,
                      children: [for (final key in keys) Expanded(child: key)],
                    ),
                  ),
                  _ValueRow(label: 'Input', child: sourceAssignments()),
                ],
              );
            },
          )
        else if (choosesSource)
          _ValueRow(label: 'Input', child: sourceAssignments()),
        if (hasReturnTrim) ...[
          if (choosesSource) const SizedBox(height: AppDesign.spaceSm),
          _InputPreampControl(
            store: store,
            leaf: 'provider:return_trim',
            label:
                store.paramMetadata('provider:return_trim')?['label']
                    as String? ??
                'Return trim',
            onFocus: onFocus,
          ),
        ],
        if (hasInputMode) ...[
          if (choosesSource || hasReturnTrim) const SizedBox(height: AppDesign.spaceSm),
          if (store.sourceMode?.editable == true)
            _ValueRow(
              label: 'Mode',
              child: _ValueKey(
                label: 'Edit shared source mode',
                value: store.sourceMode!.label,
                onTap: () => _editSourceMode(context),
              ),
            )
          else
            ConsoleReadoutRow(
              label: 'Mode',
              value: _choiceText(store, 'provider:input_mode', '–'),
            ),
        ],
        if (store.sourceSettings case final socket?) ...[
          const SizedBox(height: AppDesign.spaceSm),
          _ValueRow(
            label: 'Name',
            child: _ValueKey(
              label: 'Edit shared source name',
              value: switch (socket.name) {
                null => '–',
                '' => 'No name',
                final name => name,
              },
              onTap: socket.editable && socket.name != null
                  ? () => _editSourceName(context)
                  : null,
            ),
          ),
          const SizedBox(height: AppDesign.spaceSm),
          _ValueRow(
            label: 'Color',
            child: ConsoleSelect<double?>(
              label: 'Source color',
              expand: true,
              value: socket.color,
              displayLabel: socket.color == null
                  ? '–'
                  : socket.colors
                            .where((choice) => choice.$1 == socket.color)
                            .firstOrNull
                            ?.$2 ??
                        'Color ${socket.color!.toInt()}',
              options: socket.colors,
              onChanged: socket.editable && socket.color != null
                  ? (color) {
                      if (color != null) store.setSourceColor(socket, color);
                    }
                  : null,
            ),
          ),
          const SizedBox(height: AppDesign.spaceSm),
          ConsoleSwitchRow(
            label: 'Mute',
            semanticLabel: 'Source mute',
            value: socket.muted == true,
            onChanged: socket.editable && socket.muted != null
                ? (_) => store.setSourceMuted(socket, socket.muted != true)
                : null,
          ),
        ],
        if (store.paramApplies('provider:source_link')) ...[
          const SizedBox(height: AppDesign.spaceSm),
          onOffRow('provider:source_link', 'Follow source name'),
        ],
        if (store.paramApplies('provider:source_auto')) ...[
          const SizedBox(height: AppDesign.spaceSm),
          onOffRow('provider:source_auto', 'Auto alternate source'),
        ],
      ],
    );

    Widget phantomKey(BuildContext context) => Tooltip(
        message:
            phantomReason ??
            (phantom == null
                ? 'Waiting for 48V'
                : phantom
                ? '48V on'
                : '48V off'),
        child: ConsoleKey(
          label: '48V',
          expand: true,
          horizontalPadding: AppDesign.spaceXs,
          toggle: phantom == true,
          on: phantom == true,
          semanticLabel:
              phantomReason ??
              (phantom == null
                  ? 'Waiting for 48V'
                  : phantom
                  ? 'Turn off 48V'
                  : 'Turn on 48V'),
          onPressed: store.supports('phantom')
              ? () => _confirmPhantom(context)
              : null,
        ),
    );

    final polarityKey = KeyedSubtree(
      key: ValueKey(polarity),
      child: Tooltip(
        message: pre.invert ? 'Polarity inverted' : 'Polarity normal',
        child: ConsoleKey(
          label: 'Polarity',
          expand: true,
          horizontalPadding: AppDesign.spaceXs,
          toggle: true,
          on: pre.invert,
          semanticLabel: 'Invert polarity',
          onPressed: store.supports('polarity') ? invert : null,
        ),
      ),
    );

    final compensation = store.gainCompensation;
    final compensationField = compensation?.gainInputField;
    final input = (
      store.connectionEpoch,
      store.controlAccessEpoch,
      store.stripKey,
    );
    final more = [
      if (compensation != null && compensationField != null)
        ConsoleMoreAction('Keep level', Icons.balance, (context) {
          if (input !=
                  (
                    store.connectionEpoch,
                    store.controlAccessEpoch,
                    store.stripKey,
                  ) ||
              compensation.gainInputField != compensationField) {
            return;
          }
          _reviewGain(context, compensation, store.displayName);
        }),
    ];

    // Equal keys in one row, whatever this input has.
    final preampKeys = <Widget>[
      if (store.paramApplies('polarity')) polarityKey,
      if (hasPhantom) phantomKey(context),
    ];

    final preampControls = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceSm,
      children: [
        if (hasGain) ...[
          if (preampScope != null &&
              preampScope.editable &&
              preampScope.gainMatch.isNotEmpty)
            _ProcessingButton(
              label: 'Match gain',
              detail:
                  '${preampScope.gainMatch.length} preamps · '
                  '${preampScope.consumers.join(' · ')}',
              onTap: store.supports('gain')
                  ? () => _matchGain(context, preampScope)
                  : null,
            )
          else
            _InputPreampControl(
              store: store,
              leaf: 'gain',
              label: gainLabel,
              onFocus: onFocus,
              level: store.inputLevelDb,
            ),
        ],
        if (store.paramApplies('trim'))
          _InputPreampControl(
            store: store,
            leaf: 'trim',
            label:
                trimLabel is String &&
                    trimLabel.isNotEmpty &&
                    trimLabel != 'trim'
                ? trimLabel
                : 'Trim',
            onFocus: onFocus,
            // Without a gain the level is that of the trim.
            level: hasGain ? null : store.inputLevelDb,
          ),
        if (preampKeys.isNotEmpty)
          Row(
            spacing: AppDesign.spaceSm,
            children: [for (final key in preampKeys) Expanded(child: key)],
          ),
        if (store.paramApplies('provider:input_balance')) ...[
          _InputPreampControl(
            store: store,
            leaf: 'provider:input_balance',
            label: 'Input balance',
            onFocus: onFocus,
          ),
        ],
        if (store.paramApplies('provider:width')) ...[
          _InputPreampControl(
            store: store,
            leaf: 'provider:width',
            label: 'Stereo width',
            section: 'Stereo',
            onFocus: onFocus,
          ),
        ],
        if (reading && hasGain)
          const ConsoleText(
            'Reading the preamp',
            role: ConsoleTextRole.caption,
            tone: ConsoleTextTone.muted,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
          ),
      ],
    );

    Widget delay() => Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceSm,
      children: [
        if (store.paramApplies('delay_on')) onOffRow('delay_on', 'Delay'),
        if (store.hasDelay)
          _InputDelayControl(store: store, onFocus: onFocus)
        else
          // Native delay leaves without a structured unit codec (X32
          // `delay/time` 0.3..500 ms, protocol reference v4.09-02): generic
          // direct control where the provider range proves valid, never a
          // codec.
          _InputPreampControl(
            store: store,
            leaf: 'delay_ms',
            label: 'Time',
            section: 'Delay',
            onFocus: onFocus,
          ),
      ],
    );
    Widget insert() => store.inputInserts.isNotEmpty
        ? _InsertRow(
            key: ValueKey((
              store.connectionEpoch,
              store.controlAccessEpoch,
              store.stripKey,
            )),
            store: store,
          )
        // Provider-labelled simple insert controls supplement the richer
        // surface.
        : Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: AppDesign.spaceSm,
            children: [
              if (store.paramApplies('insert_on'))
                onOffRow('insert_on', twoInserts ? 'Pre insert' : 'Insert'),
              for (final (leaf, label) in [
                ('insert_sel', twoInserts ? 'Pre effect' : 'Effect'),
                ('provider:insert_position', 'Position'),
                ('provider:post_insert_on', 'Post insert'),
                ('provider:post_insert_mode', 'Post use'),
                ('provider:post_insert_sel', 'Post effect'),
              ])
                if (leaf == 'provider:post_insert_on') ...[
                  if (twoInserts) onOffRow(leaf, label),
                ] else if (store.paramApplies(leaf) &&
                    parameterChoices(store.paramMetadata(leaf)).isNotEmpty)
                  _ParameterChoices(
                    store: store,
                    leaf: leaf,
                    label: label,
                    fallback: '–',
                    onChanged: (value) => store.cmdParam(leaf, value),
                  ),
            ],
          );
    Widget taps() => Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceSm,
      children: [
        if (store.supports('provider:send_tap'))
          _ParameterChoices(
            store: store,
            leaf: 'provider:send_tap',
            label: 'Pre tap source',
            fallback: '–',
            onChanged: (value) => store.cmdParam('provider:send_tap', value),
          ),
        for (final send in store.sends)
          if (_ProcessingSend.hasTaps(store, send))
            _ProcessingSend(
              store: store,
              send: send,
              onFocus: onFocus,
              taps: true,
            ),
      ],
    );
    switch (part) {
      case _InputPart.source:
        return sourceControls(context);
      case _InputPart.insert:
        return insert();
      case _InputPart.delay:
        return delay();
      case _InputPart.groups:
        return _InputGroups(store: store);
      case _InputPart.automix:
        return _InputAutomix(store: store, onFocus: onFocus);
      case _InputPart.taps:
        return taps();
      case null:
    }

    // More than which input it is.
    final sourceParts =
        hasReturnTrim ||
        hasInputMode ||
        store.sourceSettings != null ||
        const [
          'source_select',
          'provider:source_link',
          'provider:source_auto',
        ].any(store.paramApplies);
    final patches = store.inputSourcePatches;
    final ValueChanged<BuildContext>? openSource = sourceParts
        ? (context) => _open(context, 'Source', _InputPart.source)
        : switch (patches) {
            [final patch] =>
              patch.editable && patch.choices.isNotEmpty
                  ? (anchor) => _pickSource(anchor, patch)
                  : null,
            [] => null,
            _ => _editSources,
          };
    ConsoleLinkRow row(String label, String value, _InputPart part) =>
        ConsoleLinkRow(
          label: label,
          value: value,
          onPressed: (context) => _open(context, label, part),
        );
    final rows = <Widget>[
      if (choosesSource || sourceParts)
        ConsoleLinkRow(
          label: 'Source',
          value: src.srcName,
          onPressed: openSource,
        ),
      if (hasInsert)
        row(
          twoInserts ? 'Inserts' : 'Insert',
          _insertSummary(),
          _InputPart.insert,
        ),
      if (store.hasDelay || store.paramApplies('delay_ms'))
        ListenableBuilder(
          listenable: store.valueChangesOf('delay_ms'),
          builder: (context, _) =>
              row('Delay', _delaySummary(), _InputPart.delay),
        ),
      if (_InputGroups.exists(store))
        row('Groups', _InputGroups.summary(store), _InputPart.groups),
      if (_InputAutomix.exists(store))
        row('Automix', _InputAutomix.summary(store), _InputPart.automix),
    ];
    final primary = [
      if (hasPreamp)
        _InputSection(
          title: hasGain || hasPhantom ? 'Preamp' : 'Input',
          more: more,
          child: preampControls,
        ),
      if (rows.isNotEmpty) ConsoleSections(children: rows),
    ];
    Widget surfaces(List<Widget> children) => Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: children,
    );

    if (store.sends.isEmpty) {
      return primary.isNotEmpty
          // Ends with its content, however tall the page is.
          ? Align(
              alignment: Alignment.topCenter,
              child: surfaces(primary),
            )
          : const Padding(
              padding: EdgeInsets.all(AppDesign.spaceLg),
              child: ConsoleText(
                'Only a fader on this channel',
                role: ConsoleTextRole.body,
                tone: ConsoleTextTone.muted,
                textAlign: TextAlign.center,
              ),
            );
    }
    final sends = _InputSection(
      title: 'Sends',
      more: [
        if (store.supports('provider:send_tap') ||
            store.sends.any((send) => _ProcessingSend.hasTaps(store, send)))
          ConsoleMoreAction(
            'Send points',
            Icons.alt_route,
            (context) => _open(context, 'Send points', _InputPart.taps),
          ),
      ],
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: AppDesign.spaceSm,
        children: [
          for (final send in store.sends)
            _ProcessingSend(store: store, send: send, onFocus: onFocus),
        ],
      ),
    );
    if (!wide || primary.isEmpty) {
      return surfaces([...primary, sends]);
    }
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: AppDesign.spaceMd,
      children: [
        Expanded(flex: 5, child: surfaces(primary)),
        Expanded(flex: 7, child: sends),
      ],
    );
  }

  String _insertSummary() {
    final rows = store.inputInserts;
    if (rows.isNotEmpty) {
      final power = rows.where((row) => row.insertPower).firstOrNull;
      if (power != null && power.value != 1) return 'Off';
      return rows.where((row) => row.insertSource).firstOrNull?.valueLabel ??
          rows.first.valueLabel ??
          '–';
    }
    final on = [
      for (final (power, effect) in const [
        ('insert_on', 'insert_sel'),
        ('provider:post_insert_on', 'provider:post_insert_sel'),
      ])
        if (store.paramApplies(power)
            ? store.paramBool(power) == true
            : store.paramApplies(effect))
          store.paramApplies(effect) ? _choiceText(store, effect, 'On') : 'On',
    ];
    return on.isEmpty ? 'Off' : on.join(', ');
  }

  String _delaySummary() {
    if (store.paramApplies('delay_on') && store.paramBool('delay_on') != true) {
      return 'Off';
    }
    if (store.hasDelay) {
      return switch (store.delay) {
        null => '–',
        final delay =>
          '${delay.value.toStringAsFixed(delay.precision)} ${delay.unitLabel}',
      };
    }
    final value = store.paramNum('delay_ms');
    return value == null || !value.isFinite
        ? '–'
        : '${value.toStringAsFixed(1)} ms';
  }
}

/// Switches one part of the signal path on. The row beside it says which.
class _PowerKey extends StatelessWidget {
  final String label;
  final bool on;
  final VoidCallback? onTap;
  const _PowerKey({
    required this.label,
    required this.on,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) => ConsoleKey(
    label: label,
    toggle: true,
    on: on,
    width: AppDesign.touchTarget,
    horizontalPadding: 0,
    glyph: const Icon(Icons.power_settings_new, size: AppDesign.iconSize),
    onPressed: onTap,
  );
}

/// Picking a processor must never enable it. The switch can include another
/// strip even when the selector applies only to this strip.
class _InsertRow extends StatefulWidget {
  const _InsertRow({super.key, required this.store});
  final ChannelStore store;

  @override
  State<_InsertRow> createState() => _InsertRowState();
}

class _InsertRowState extends State<_InsertRow> {
  bool _pending = false;
  String? _error;

  bool _current(DestinationControlVm row) =>
      mounted &&
      !_pending &&
      row.available &&
      widget.store.inputInserts.contains(row) &&
      widget.store.destinationControlIsCurrent(row);

  Future<void> _switch(DestinationControlVm row) async {
    if (!_current(row) || !row.insertPower || row.authority != 'verified') {
      return;
    }
    setState(() {
      _pending = true;
      _error = null;
    });
    final error =
        await widget.store.setDestinationControl(row, row.value == 1 ? 0 : 1);
    if (!mounted) return;
    setState(() {
      _pending = false;
      _error = error;
    });
  }

  void _choose(DestinationControlVm row) {
    if (!_current(row)) return;
    final store = widget.store;
    setState(() => _error = null);
    showConsoleDialog<void>(context,
        builder: (_) => DestinationControlEditor(
            quickChoice: true,
            changes: store,
            accessEpoch: () => store.controlAccessEpoch,
            isCurrent: (r) => mounted && widget.store == store && _current(r),
            apply: store.setDestinationControl,
            control: row));
  }

  Widget _picker(DestinationControlVm row, {String? label}) {
    final enabled = _current(row);
    final detail = row.valueLabel ?? '–';
    final action = enabled ? () => _choose(row) : null;
    return _ValueRow(
        label: label ?? row.label,
        child: _ValueKey(label: row.label, value: detail, onTap: action));
  }

  @override
  Widget build(BuildContext context) {
    final rows = widget.store.inputInserts;
    final source = rows.where((r) => r.insertSource).singleOrNull;
    final power = rows.where((r) => r.insertPower).singleOrNull;
    if (rows.length != 2 ||
        source == null ||
        power == null ||
        power.target != source.target) {
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: AppDesign.spaceSm,
        children: [for (final row in rows) _picker(row)],
      );
    }
    final verified = power.authority == 'verified' && power.available;
    final enabled = verified && _current(power);
    final active = power.value == 1;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceSm,
      children: [
        Row(
          spacing: AppDesign.spaceSm,
          children: [
            const Expanded(child: ConsoleRowName('Insert')),
            if (power.members.length > 1) const _LinkedEditIcon(),
            if (_pending)
              const SizedBox.square(
                dimension: AppDesign.removeIconSize,
                child: CircularProgressIndicator(strokeWidth: 2),
              ),
            ConsoleSwitch(
              label: power.label,
              value: active,
              onChanged: enabled ? (_) => _switch(power) : null,
            ),
          ],
        ),
        _picker(source, label: 'Effect'),
        ConsoleFeedback(message: _error),
      ],
    );
  }
}

/// One group of the page, with the menu of what is needed less often.
class _InputSection extends StatelessWidget {
  final String title;
  final List<ConsoleMoreAction> more;
  final Widget child;
  const _InputSection({
    required this.title,
    this.more = const [],
    required this.child,
  });

  @override
  Widget build(BuildContext context) => ConsoleGroup(
    title: title,
    end: more.isEmpty ? null : ConsoleMoreKey(actions: more),
    children: [child],
  );
}

class _InputDelayControl extends StatelessWidget {
  final ChannelStore store;
  final ValueChanged<ChannelFocus> onFocus;
  const _InputDelayControl({required this.store, required this.onFocus});

  @override
  Widget build(BuildContext context) {
    final snapshot = store.delay;
    final sameStrip = _sameStrip(store);
    bool current() =>
        snapshot != null &&
        sameStrip() &&
        store.delay?.context == snapshot.context;
    String readout(ChannelDelayVm value) =>
        '${value.value.toStringAsFixed(value.precision)} ${value.unitLabel}';
    void apply(double value) {
      if (current()) store.setDelay(snapshot!, value);
    }

    void focus() {
      if (snapshot == null || !snapshot.editable || !current()) return;
      onFocus(
        ChannelFocus(
          title: 'Delay',
          label: snapshot.unitLabel,
          fullLabel: 'Delay',
          compactLabel: 'Delay',
          valueListenable: store,
          text: () =>
              current() ? readout(store.delay!) : 'Reopen delay control',
          entryText: () => current() ? store.delay!.value.toString() : '',
          min: snapshot.min,
          max: snapshot.max,
          resolveRange: () => current() && store.delay?.editable == true
              ? [snapshot.min, snapshot.max]
              : null,
          apply: apply,
        ),
      );
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        ConsoleSlider(
          label: 'Time',
          semanticLabel: 'Delay time',
          headed: true,
          fillFromStart: true,
          value: snapshot?.value ?? 0,
          min: snapshot?.min ?? 0,
          max: snapshot?.max ?? 1,
          text: snapshot == null ? '–' : readout(snapshot),
          spoken: snapshot == null
              ? null
              : (v) => '${v.toStringAsFixed(snapshot.precision)} '
                    '${snapshot.unitLabel}',
          enabled: snapshot?.editable == true,
          onFocus: focus,
          onChanged: (value) {
            apply(value);
            focus();
          },
        ),
        const SizedBox(height: AppDesign.spaceSm),
        _ParameterChoices(
          store: store,
          leaf: 'provider:delay_unit',
          label: 'Unit',
          fallback: '–',
          onChanged: (value) => store.cmdParam('provider:delay_unit', value),
        ),
      ],
    );
  }
}

// A missing range never enables an editing surface.
({double min, double max})? _inputRange(Map<String, dynamic>? metadata) {
  final min = metadata?['min'], max = metadata?['max'];
  if (min is! num ||
      max is! num ||
      !min.isFinite ||
      !max.isFinite ||
      min >= max) {
    return null;
  }
  return (min: min.toDouble(), max: max.toDouble());
}

class _InputPreampControl extends StatelessWidget {
  final ChannelStore store;
  final String leaf, label, section;
  final ValueChanged<ChannelFocus> onFocus;
  final Widget? trailing;

  /// One of the rows of the Input page, over its full width with a scale.
  final bool headed;

  /// The level it sets.
  final ValueListenable<double>? level;
  const _InputPreampControl({
    required this.store,
    required this.leaf,
    required this.label,
    required this.onFocus,
    this.section = 'Input',
    this.trailing,
    this.headed = true,
    this.level,
  });

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: store.valueChangesOf(leaf),
    builder: (context, _) => _control(context),
  );

  Widget _control(BuildContext context) {
    final palette = ConsolePalette.of(context);
    // The cap stays where it was left until the mixer answers.
    final sent = store.sentParam(leaf);
    final metadata = sent?.metadata ?? store.paramMetadata(leaf);
    final range = _inputRange(metadata);
    final value = sent?.value ?? store.paramNum(leaf);
    final unit = metadata?['unit'] as String? ?? '';
    final increment = parameterStep(metadata);
    final scope = leaf == 'gain' ? store.preampScope : null;
    final stage = store.inputStageContext(leaf);
    final missingStep = increment == null &&
        (metadata?['step'] != null || leaf == 'provider:return_trim');
    String readout(double v) =>
        '${v.toStringAsFixed(increment?.decimals ?? 1)}${unit.isEmpty ? '' : ' $unit'}';
    final enabled =
        store.supports(leaf) &&
        value != null &&
        value.isFinite &&
        range != null &&
        !missingStep;
    final text =
        !store.capabilitiesReady ||
            value == null ||
            !value.isFinite ||
            sent == null && !store.supports(leaf)
        ? '–'
        : readout(value);
    // A guarded edit waits for its readback, so it commits once on release.
    final release = scope != null || stage != null;
    void focusPreamp([double? dragged]) {
      if (!enabled) return;
      onFocus(
        _parameterFocus(
          store,
          leaf,
          section,
          label,
          () {
            if (dragged != null) return readout(dragged);
            final live = store.sentParam(leaf)?.value ?? store.paramNum(leaf);
            return live == null ? '–' : readout(live);
          },
          (v) => store.setPreamp(leaf, v),
          increment: increment,
        ),
      );
    }

    void commit(double v) {
      if (stage != store.inputStageContext(leaf)) return;
      if (scope != null &&
          (scope.context != store.preampScope?.context ||
              scope.gain != store.preampScope?.gain)) {
        return;
      }
      store.setPreamp(leaf, increment?.snap(v) ?? v);
      focusPreamp();
    }

    return ConsoleSlider(
      // Captured linked-stage and preamp scope bind a drag to what was shown.
      key: ValueKey((
        store.connectionEpoch,
        store.controlAccessEpoch,
        store.stripKey,
        scope?.context,
        scope?.gain,
        stage,
        leaf,
        increment,
      )),
      label: label,
      compact: true,
      inline: true,
      headed: headed,
      scale: headed ? increment : null,
      level: level,
      format: (v) => readout(increment?.snap(v) ?? v),
      color: headed ? null : palette.success,
      fillFromStart: !headed || leaf == 'gain',
      solidFill: true,
      value: value != null && value.isFinite ? value : range?.min ?? 0,
      resetValue: range == null
          ? null
          : numericResetValue(
              range.min,
              range.max,
              nativeDefault: metadata?['default'],
            ),
      min: range?.min ?? 0,
      max: range?.max ?? 1,
      text: text,
      enabled: enabled,
      sent: sent != null,
      onFocus: enabled ? focusPreamp : null,
      onChanged: release
          ? (v) => focusPreamp(increment?.snap(v) ?? v)
          : commit,
      onChangeEnd: release ? commit : null,
      trailing: trailing,
    );
  }
}
