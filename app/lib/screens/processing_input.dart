part of 'channel.dart';

class _InputTab extends StatelessWidget {
  final ChannelStore store;
  final ValueChanged<ChannelFocus> onFocus;
  const _InputTab({required this.store, required this.onFocus});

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
                            padding: const EdgeInsets.only(bottom: 6),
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
            actions: [
              ConsoleButton(
                variant: ConsoleButtonVariant.quiet,
                size: ConsoleButtonSize.regular,
                onPressed: () => Navigator.pop(dialogContext, false),
                label: 'Cancel',
              ),
              ConsoleButton(
                variant: ConsoleButtonVariant.primary,
                size: ConsoleButtonSize.regular,
                onPressed: targetCurrent()
                    ? () => Navigator.pop(dialogContext, true)
                    : null,
                label: current ? 'Turn off' : 'Turn on',
              ),
            ],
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
                      padding: const EdgeInsets.only(bottom: 7),
                      child: _ProcessingButton(
                        label: choice.label,
                        active: selected == choice.value,
                        onTap: current()
                            ? () => setLocalState(() => selected = choice.value)
                            : null,
                      ),
                    ),
                ],
              ),
              actions: [
                ConsoleButton(
                  variant: ConsoleButtonVariant.quiet,
                  size: ConsoleButtonSize.regular,
                  onPressed: () => Navigator.pop(dialogContext),
                  label: 'Cancel',
                ),
                ConsoleButton(
                  variant: ConsoleButtonVariant.primary,
                  size: ConsoleButtonSize.regular,
                  onPressed: current() && selected != snapshot.mode
                      ? () => Navigator.pop(dialogContext, selected)
                      : null,
                  label: 'Apply',
                ),
              ],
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
    await showAnchoredPopover<void>(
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
                        child:
                            ConsoleSelect<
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
                            ),
                      ),
                    ],
                  ),
                  if (patch.unavailableReason != null)
                    ConsoleText(
                      patch.unavailableReason!,
                      role: ConsoleTextRole.body,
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
    final gainReason = store.localAccessMessage('gain') ??
        (store.preampGainAvailable == false
            ? store.preampGainReason ?? 'Gain unavailable for this source'
            : null);
    final reading =
        store.capabilitiesReady &&
        store.paramMetadata('gain')?['available'] == false &&
        store.preampGainAvailable == null;
    // Dimmed controls say why; one reason that covers both is shown once.
    final preampReasons = {
      if (store.paramApplies('gain')) ?gainReason,
      if (store.paramApplies('phantom')) ?phantomReason,
      if (reading && store.paramApplies('gain')) 'Reading the preamp',
    };
    final trimLabel = store.paramMetadata('trim')?['label'];
    final pair = preampScope?.gainPair;
    final gainLabel = pair != null
        ? 'Gain · ${preampScope!.source} + $pair'
        : (preampScope?.consumers.length ?? 0) > 1
            ? 'Gain · ${preampScope!.consumers.length} channels'
            : 'Gain';
    final hasReturnTrim = store.paramApplies('provider:return_trim');
    final hasSource =
        store.inputSource != null ||
        hasReturnTrim ||
        const [
          'source',
          'source_a',
          'usbreturn',
          'provider:input_mode',
          'provider:source_auto',
        ].any(store.paramApplies);
    final hasPreamp = const [
      'gain',
      'trim',
      'polarity',
      'phantom',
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
    final hasSignalPath =
        store.hasDelay || store.paramApplies('delay_ms') || hasInsert;
    final hasAssignments =
        store.supports('automix_group') ||
        store.paramApplies('automix_group') ||
        store.paramApplies('automix_weight') ||
        store.paramApplies('provider:automix_gain') ||
        store.paramApplies('lr_assign') ||
        store.subgroupCount > 0 ||
        store.dcaCount > 0 ||
        store.muteGroupCount > 0;

    Widget onOffRow(String leaf, String label) {
      final on = store.paramBool(leaf) == true;
      return _InputToggleRow(
        label: label,
        value: on ? 'On' : 'Off',
        active: on,
        enabled: store.supports(leaf),
        onTap: () => store.cmdParam(leaf, store.paramBool(leaf) != true),
      );
    }

    Widget sourceAssignments() => Builder(
      builder: (anchor) => ConsoleKey(
        label: src.srcName,
        semanticLabel: 'Source assignments, ${src.srcName}',
        expand: true,
        trailing: const Icon(Icons.expand_more, size: AppDesign.sectionTitle),
        onPressed: store.inputSourcePatches.isNotEmpty
            ? () => _editSources(anchor)
            : null,
        unavailableReason: 'Source assignments are unavailable on this device.',
      ),
    );

    final sourceControls = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (store.paramApplies('source_select'))
          LayoutBuilder(
            builder: (context, constraints) {
              final inline = constraints.maxWidth >= AppDesign.touchTarget * 6;
              final selector = Row(
                children: [
                  if (inline)
                    sourceKeyControl(0, 'A')
                  else
                    Expanded(child: sourceKeyControl(0, 'A')),
                  const SizedBox(width: AppDesign.spaceXs),
                  if (inline)
                    sourceKeyControl(1, 'B')
                  else
                    Expanded(child: sourceKeyControl(1, 'B')),
                  if (inline) ...[
                    const SizedBox(width: AppDesign.spaceSm),
                    Expanded(child: sourceAssignments()),
                  ],
                ],
              );
              return inline
                  ? selector
                  : Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        selector,
                        const SizedBox(height: AppDesign.spaceXs),
                        sourceAssignments(),
                      ],
                    );
            },
          )
        else
          Builder(
            builder: (anchor) => _ProcessingButton(
              label: 'Source',
              detail: src.srcName,
              semanticsLabel: 'Choose input source',
              onTap: store.inputSourcePatches.isNotEmpty
                  ? () => _editSources(anchor)
                  : null,
            ),
          ),
        if (hasReturnTrim) ...[
          const SizedBox(height: 10),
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
        if (store.paramApplies('provider:input_mode')) ...[
          const SizedBox(height: 10),
          if (store.sourceMode?.editable == true)
            _ProcessingButton(
              label: 'Source mode',
              detail: store.sourceMode!.label,
              semanticsLabel: 'Edit shared source mode',
              onTap: () => _editSourceMode(context),
            )
          else
            _InputReadout(
              label: 'Source mode',
              value: _choiceText(store, 'provider:input_mode', '–'),
            ),
        ],
        if (store.sourceSettings case final socket?) ...[
          const SizedBox(height: AppDesign.spaceSm),
          _ProcessingButton(
            label: 'Source name',
            detail: socket.name == null
                ? '–'
                : socket.name!.isEmpty
                ? 'No name'
                : socket.name!,
            semanticsLabel: 'Edit shared source name',
            onTap: socket.editable && socket.name != null
                ? () => _editSourceName(context)
                : null,
          ),
          const SizedBox(height: AppDesign.spaceSm),
          Row(
            children: [
              Expanded(
                child: ConsoleText(
                  'Source color',
                  role: ConsoleTextRole.body,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              const SizedBox(width: AppDesign.spaceSm),
              Flexible(
                child: Align(
                  alignment: Alignment.centerRight,
                  child: ConsoleSelect<double?>(
                    label: 'Source color',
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
                            if (color != null) {
                              store.setSourceColor(socket, color);
                            }
                          }
                        : null,
                  ),
                ),
              ),
            ],
          ),
          const SizedBox(height: AppDesign.spaceSm),
          _InputToggleRow(
            label: 'Source mute',
            value: socket.muted == true ? 'On' : 'Off',
            active: socket.muted == true,
            enabled: socket.editable && socket.muted != null,
            onTap: () => store.setSourceMuted(socket, socket.muted != true),
          ),
        ],
        if (store.paramApplies('provider:source_link')) ...[
          const SizedBox(height: AppDesign.spaceSm),
          onOffRow('provider:source_link', 'Follow source name'),
        ],
        if (store.paramApplies('provider:source_auto')) ...[
          const SizedBox(height: 8),
          onOffRow('provider:source_auto', 'Auto alternate source'),
        ],
      ],
    );

    Widget phantomKey(BuildContext context) => SizedBox(
      width: 72,
      child: Tooltip(
        message:
            phantomReason ??
            (phantom == null
                ? 'Waiting for 48V'
                : phantom
                ? '48V on'
                : '48V off'),
        child: _ProcessingButton(
          label: '48V',
          active: phantom == true,
          semanticsLabel:
              phantomReason ??
              (phantom == null
                  ? 'Waiting for 48V'
                  : phantom
                  ? 'Turn off 48V'
                  : 'Turn on 48V'),
          onTap: store.supports('phantom')
              ? () => _confirmPhantom(context)
              : null,
        ),
      ),
    );

    final polarityKey = KeyedSubtree(
      key: ValueKey(polarity),
      child: Tooltip(
        message: pre.invert ? 'Polarity inverted' : 'Polarity normal',
        child: _ProcessingButton(
          label: 'Ø',
          active: pre.invert,
          semanticsLabel: 'Invert polarity',
          onTap: store.supports('polarity') ? invert : null,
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
    final compensate = compensation == null || compensationField == null
        ? null
        : ConsoleIconButton(label: 'Gain compensation', onPressed: () {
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
            }, child: const Icon(Icons.balance_outlined, size: 21));

    final preampControls = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceSm,
      children: [
        if (store.paramApplies('gain')) ...[
          if (preampScope != null && preampScope.gainMatch.isNotEmpty)
            _ProcessingButton(
              label: 'Match gain',
              detail:
                  store.localAccessMessage('gain') ??
                  (!preampScope.editable || !store.supports('gain')
                      ? 'Gain unavailable'
                      : '${preampScope.gainMatch.length} preamps · '
                            '${preampScope.consumers.join(' · ')}'),
              onTap: preampScope.editable && store.supports('gain')
                  ? () => _matchGain(context, preampScope)
                  : null,
            )
          else
            _InputPreampControl(
              store: store,
              leaf: 'gain',
              label: gainLabel,
              onFocus: onFocus,
              trailing: compensationField == 'gain' ? compensate : null,
            ),
        ],
        if (store.paramApplies('trim')) ...[
          LayoutBuilder(
            builder: (context, box) {
              final phantom = store.paramApplies('phantom')
                  ? phantomKey(context)
                  : null;
              final keys = Row(
                mainAxisSize: MainAxisSize.min,
                spacing: AppDesign.spaceSm,
                children: [
                  if (compensationField == 'trim') ?compensate,
                  polarityKey,
                  ?phantom,
                ],
              );
              // Beside the keys a narrow card has no room for the name.
              final narrow = box.maxWidth < AppDesign.touchTarget * 5;
              return Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                spacing: AppDesign.spaceSm,
                children: [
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
                    trailing: narrow ? null : keys,
                  ),
                  if (narrow)
                    Align(alignment: Alignment.centerRight, child: keys),
                ],
              );
            },
          ),
        ],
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
        // Without a trim row the keys share a row of their own.
        if (!store.paramApplies('trim') &&
            (store.paramApplies('polarity') || store.paramApplies('phantom')))
          Wrap(
            spacing: AppDesign.spaceSm,
            runSpacing: AppDesign.spaceSm,
            children: [
              if (store.paramApplies('polarity')) polarityKey,
              if (store.paramApplies('phantom')) phantomKey(context),
            ],
          ),
        if (preampReasons.isNotEmpty)
          ConsoleText(
            preampReasons.join('. '),
            role: ConsoleTextRole.caption,
            tone: ConsoleTextTone.muted,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
          ),
      ],
    );

    final signalPathControls = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (store.hasDelay) ...[
          _InputDelayControl(store: store, onFocus: onFocus),
          if (hasInsert) const SizedBox(height: 12),
        ],
        // Native delay leaves without a structured unit codec (X32
        // `delay/time` 0.3..500 ms, protocol reference v4.09-02): generic direct
        // control where the provider range proves valid, never a codec.
        if (!store.hasDelay && store.paramApplies('delay_ms')) ...[
          _InputPreampControl(
            store: store,
            leaf: 'delay_ms',
            label: 'Delay',
            onFocus: onFocus,
            trailing: _delayOnButton(store),
          ),
          const SizedBox(height: 12),
        ],
        if (store.inputInserts.isNotEmpty)
          _InsertRow(
            key: ValueKey((
              store.connectionEpoch,
              store.controlAccessEpoch,
              store.stripKey,
            )),
            store: store,
          ),
        // Provider-labelled simple insert controls supplement the richer surface.
        if (store.inputInserts.isEmpty && store.paramApplies('insert_on')) ...[
          onOffRow('insert_on', twoInserts ? 'Pre insert' : 'Insert'),
          if (store.paramApplies('insert_sel') ||
              store.paramApplies('provider:insert_position'))
            const SizedBox(height: 8),
        ],
        if (store.inputInserts.isEmpty)
          for (final (leaf, label) in [
            ('insert_sel', twoInserts ? 'Pre insert effect' : 'Insert source'),
            ('provider:insert_position', 'Insert position'),
            ('provider:post_insert_on', 'Post insert'),
            ('provider:post_insert_mode', 'Post insert use'),
            ('provider:post_insert_sel', 'Post insert effect'),
          ])
            if (leaf == 'provider:post_insert_on') ...[
              if (twoInserts) ...[
                onOffRow(leaf, label),
                const SizedBox(height: 8),
              ],
            ] else if (store.paramApplies(leaf) &&
                parameterChoices(store.paramMetadata(leaf)).isNotEmpty) ...[
              _ParameterChoices(
                store: store,
                leaf: leaf,
                label: label,
                fallback: '–',
                compact: true,
                onChanged: (value) => store.cmdParam(leaf, value),
              ),
              const SizedBox(height: 8),
            ],
      ],
    );

    final primary = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (hasSource) ...[
          _InputSection(title: 'Source', child: sourceControls),
          const SizedBox(height: 12),
        ],
        if (hasPreamp) ...[
          _InputSection(title: 'Preamp', child: preampControls),
          const SizedBox(height: 12),
        ],
        if (hasSignalPath) ...[
          _InputSection(title: 'Signal path', child: signalPathControls),
          const SizedBox(height: 12),
        ],
        if (hasAssignments)
          _InputSection(
            title: 'Assignments & automix',
            child: _InputAssignments(store: store, onFocus: onFocus),
          ),
      ],
    );

    final hasSends =
        store.sends.isNotEmpty || store.supports('provider:send_tap');
    final hasPrimary =
        hasSource || hasPreamp || hasSignalPath || hasAssignments;
    if (!hasSends) {
      return hasPrimary
          ? primary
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
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (store.supports('provider:send_tap')) ...[
            _ParameterChoices(
              store: store,
              leaf: 'provider:send_tap',
              label: 'Pre tap source',
              fallback: '–',
              compact: true,
              onChanged: (value) => store.cmdParam('provider:send_tap', value),
            ),
            if (store.sends.isNotEmpty) const SizedBox(height: 12),
          ],
          for (var i = 0; i < store.sends.length; i++) ...[
            if (i > 0) const SizedBox(height: AppDesign.spaceXs),
            _ProcessingSend(
              store: store,
              send: store.sends[i],
              wide: wide,
              onFocus: onFocus,
            ),
          ],
        ],
      ),
    );
    if (!wide) {
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [primary, const SizedBox(height: 12), sends],
      );
    }
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Expanded(
          flex: 5,
          child: Padding(
            padding: const EdgeInsets.only(right: 8),
            child: primary,
          ),
        ),
        Expanded(
          flex: 7,
          child: Padding(padding: const EdgeInsets.only(left: 8), child: sends),
        ),
      ],
    );
  }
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

  Widget _picker(DestinationControlVm row, {bool compact = false}) {
    final enabled = _current(row);
    final detail = row.valueLabel ?? 'Unavailable';
    final action = enabled ? () => _choose(row) : null;
    return Semantics(
        button: true,
        enabled: enabled,
        excludeSemantics: true,
        label: row.label,
        value: detail,
        onTap: action,
        child: _ProcessingButton(
            label: compact ? 'Insert' : row.label,
            detail: detail,
            onTap: action));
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
      return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        for (var i = 0; i < rows.length; i++) ...[
          if (i > 0) const SizedBox(height: 8),
          _picker(rows[i]),
        ],
      ]);
    }
    final palette = ConsolePalette.of(context);
    final verified = power.authority == 'verified' && power.available;
    final enabled = verified && _current(power);
    final active = power.value == 1;
    final change = enabled ? () => _switch(power) : null;
    final label = !verified
        ? '${power.label} unavailable'
        : active
            ? 'Bypass ${power.label}'
            : 'Enable ${power.label}';
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      Row(children: [
        Expanded(child: _picker(source, compact: true)),
        const SizedBox(width: 6),
        if (power.members.length > 1) const _LinkedEditIcon(),
        Semantics(
            label: label,
            excludeSemantics: true,
            enabled: enabled,
            toggled: verified ? active : null,
            onTap: change,
            child: ConsoleIconButton(label: label, onPressed: change, child: IconTheme.merge(data: IconThemeData(color: active ? palette.accent : palette.offIcon(palette.textSecondary)), child: _pending
                    ? const SizedBox.square(
                        dimension: 18,
                        child: CircularProgressIndicator(strokeWidth: 2))
                    : Icon(verified ? Icons.power_settings_new : Icons.sync)))),
      ]),
      ConsoleFeedback(message: _error),
    ]);
  }
}

class _InputSection extends StatelessWidget {
  final String title;
  final Widget child;
  const _InputSection({required this.title, required this.child});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return DecoratedBox(
      decoration: BoxDecoration(
        color: palette.slot,
        border: Border.all(color: palette.slotBorder),
        borderRadius: AppDesign.radius,
      ),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(12, 11, 12, 12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              title,
              style: consoleTextStyle(
                context,
                ConsoleTextRole.controlLabel,
                weight: FontWeight.w600,
              ),
            ),
            const SizedBox(height: 10),
            child,
          ],
        ),
      ),
    );
  }
}

class _InputReadout extends StatelessWidget {
  final String label, value;
  const _InputReadout({required this.label, required this.value});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return Container(
      constraints: const BoxConstraints(minHeight: 54),
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      decoration: BoxDecoration(
        color: palette.panel,
        border: Border.all(color: palette.linePanel),
        borderRadius: AppDesign.radius,
      ),
      child: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            label,
            style: consoleTextStyle(
              context,
              ConsoleTextRole.caption,
              tone: ConsoleTextTone.muted,
            ),
          ),
          const SizedBox(height: 2),
          Text(
            value,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: consoleTextStyle(context, ConsoleTextRole.controlLabel),
          ),
        ],
      ),
    );
  }
}

class _InputToggleRow extends StatelessWidget {
  final String label, value;
  final bool active, enabled;
  final VoidCallback onTap;
  const _InputToggleRow({
    required this.label,
    required this.value,
    required this.active,
    required this.enabled,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return Row(
      children: [
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Semantics(
                label: '$label, $value',
                excludeSemantics: true,
                child: Text(
                  label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: consoleTextStyle(context, ConsoleTextRole.body),
                ),
              ),
            ],
          ),
        ),
        const SizedBox(width: 10),
        ConstrainedBox(
          constraints: const BoxConstraints(minWidth: 64),
          child: _ProcessingButton(
            label: 'On',
            active: active,
            semanticsLabel: label,
            onTap: enabled ? onTap : null,
          ),
        ),
      ],
    );
  }
}

Widget _delayOnButton(ChannelStore store) => _ProcessingButton(
  label: 'On',
  active: store.paramBool('delay_on') == true,
  semanticsLabel: 'Delay enabled',
  onTap: store.supports('delay_on')
      ? () => store.cmdParam('delay_on', store.paramBool('delay_on') != true)
      : null,
);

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
          label: 'Delay',
          compact: true,
          inline: true,
          fillFromStart: true,
          solidFill: true,
          color: ConsolePalette.of(context).success,
          value: snapshot?.value ?? 0,
          min: snapshot?.min ?? 0,
          max: snapshot?.max ?? 1,
          text: snapshot == null ? '–' : readout(snapshot),
          enabled: snapshot?.editable == true,
          onFocus: focus,
          onChanged: (value) {
            apply(value);
            focus();
          },
          trailing: _delayOnButton(store),
        ),
        const SizedBox(height: 7),
        _ParameterChoices(
          store: store,
          leaf: 'provider:delay_unit',
          label: 'Delay unit',
          fallback: '–',
          compact: true,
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
  const _InputPreampControl({
    required this.store,
    required this.leaf,
    required this.label,
    required this.onFocus,
    this.section = 'Input',
    this.trailing,
  });

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final metadata = store.paramMetadata(leaf);
    final range = _inputRange(metadata);
    final value = store.paramNum(leaf);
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
        store.localAccessMessage(leaf) ??
        (!store.capabilitiesReady
            ? '–'
            : leaf == 'gain' && store.preampGainAvailable == false
            ? store.preampGainReason ?? 'Unavailable for this source'
            : metadata == null
            ? 'Not supported'
            : value == null || !value.isFinite || !store.supports(leaf)
            ? '–'
            : range == null || missingStep
            ? '${readout(value)}, range unavailable'
            : readout(value));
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
            final live = store.paramNum(leaf);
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
      color: leaf == 'gain' ? palette.mute : palette.success,
      fillFromStart: true,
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
      onFocus: enabled ? focusPreamp : null,
      onChanged: release
          ? (v) => focusPreamp(increment?.snap(v) ?? v)
          : commit,
      onChangeEnd: release ? commit : null,
      trailing: trailing,
    );
  }
}
