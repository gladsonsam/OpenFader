part of 'channel.dart';

class _InputTab extends StatelessWidget {
  final ChannelStore store;
  final ValueChanged<ChannelFocus> onFocus;
  const _InputTab({required this.store, required this.onFocus});

  Future<void> _confirmPhantom(BuildContext context) async {
    final current = store.paramBool('phantom');
    if (!store.supports('phantom') || current == null) return;
    final epoch = store.connectionEpoch;
    final accessEpoch = store.controlAccessEpoch;
    final key = store.stripKey;
    final name = store.displayName;
    Object sourceContext() {
      final source = store.source;
      return (
        source.sourceA,
        source.sourceB,
        source.selected,
        source.usbReturn,
        source.srcName,
        source.srcGroup,
      );
    }

    final target = sourceContext();
    bool targetCurrent() =>
        store.connectionEpoch == epoch &&
        store.controlAccessEpoch == accessEpoch &&
        store.stripKey == key &&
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
              targetCurrent()
                  ? '${current ? 'Disable' : 'Enable'} phantom power for $name?'
                  : 'The channel, source, or connection changed. Reopen this confirmation.',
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

  Future<void> _editSources(BuildContext context) async {
    final epoch = store.connectionEpoch;
    final access = store.controlAccessEpoch;
    final key = store.stripKey;
    bool current() =>
        store.connectionEpoch == epoch &&
        store.controlAccessEpoch == access &&
        store.stripKey == key;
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

  Future<void> _editInsert(BuildContext context) async {
    final snapshot = store.inputInsert;
    if (snapshot == null || !snapshot.editable) return;
    var sending = false;
    String? error;
    await showConsoleDialog<void>(
      context,
      builder: (dialogContext) => StatefulBuilder(
        builder: (context, setLocalState) => ListenableBuilder(
          listenable: store,
          builder: (context, _) {
            final current =
                store.inputInsert?.context == snapshot.context &&
                store.inputInsert?.editable == true;
            return ConsoleDialog(
              title: 'Insert',
              content: SizedBox(
                width: 420,
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    CompactChoicePicker<DestinationChoiceVm>(
                      choices: snapshot.choices,
                      label: (option) => option.label,
                      selected: (option) => option.value == snapshot.value,
                      onSelected: current && !sending
                          ? (option) async {
                              if (option.value == snapshot.value) {
                                return;
                              }
                              setLocalState(() {
                                sending = true;
                                error = null;
                              });
                              final result = await store.setInputInsert(
                                snapshot,
                                option.value,
                              );
                              if (!dialogContext.mounted) return;
                              if (result == null) {
                                Navigator.pop(dialogContext);
                              } else {
                                setLocalState(() {
                                  sending = false;
                                  error = result;
                                });
                              }
                            }
                          : null,
                    ),
                    if (!current)
                      const Text(
                        'The channel or connection changed. Reopen this control.',
                      ),
                    if (sending) const LinearProgressIndicator(),
                    if (error != null) ...[
                      const SizedBox(height: 8),
                      Text(error!),
                    ],
                  ],
                ),
              ),
              actions: [
                ConsoleButton(
                  variant: ConsoleButtonVariant.quiet,
                  size: ConsoleButtonSize.regular,
                  onPressed: sending
                      ? null
                      : () => Navigator.pop(dialogContext),
                  label: 'Cancel',
                ),
              ],
            );
          },
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final wide = MediaQuery.sizeOf(context).width >= AppDesign.phoneBreakpoint;
    final src = store.source;
    final sourceEpoch = store.connectionEpoch;
    final sourceAccess = store.controlAccessEpoch;
    final sourceKey = store.stripKey;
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
                if (store.connectionEpoch == sourceEpoch &&
                    store.controlAccessEpoch == sourceAccess &&
                    store.stripKey == sourceKey &&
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
    final hasSource =
        store.inputSource != null ||
        store.paramApplies('source') ||
        store.paramApplies('source_a') ||
        store.paramApplies('usbreturn') ||
        store.paramApplies('provider:input_mode') ||
        store.paramApplies('provider:source_auto');
    final hasPreamp =
        store.paramApplies('gain') ||
        store.paramApplies('trim') ||
        store.paramApplies('polarity') ||
        store.paramApplies('phantom') ||
        store.paramApplies('provider:input_balance') ||
        store.paramApplies('provider:width');
    final hasSignalPath =
        store.hasDelay ||
        store.paramApplies('delay_ms') ||
        store.inputInserts.isNotEmpty ||
        store.paramApplies('insert_on') ||
        store.paramApplies('insert_sel') ||
        store.paramApplies('provider:insert_position');
    final hasAssignments =
        store.supports('automix_group') ||
        store.paramApplies('lr_assign') ||
        store.subgroupCount > 0 ||
        store.dcaCount > 0 ||
        store.muteGroupCount > 0 ||
        store.viewGroupCount > 0 ||
        store.automixSettings.isNotEmpty ||
        store.paramApplies('automix_weight') ||
        store.paramApplies('provider:automix_gain');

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
              value: _choiceText(store, 'provider:input_mode', 'Loading…'),
            ),
        ],
        if (store.paramApplies('provider:source_auto')) ...[
          const SizedBox(height: 8),
          _InputToggleRow(
            label: 'Auto alternate source',
            value: store.paramBool('provider:source_auto') == true
                ? 'On'
                : 'Off',
            active: store.paramBool('provider:source_auto') == true,
            enabled: store.supports('provider:source_auto'),
            onTap: () => store.cmdParam(
              'provider:source_auto',
              store.paramBool('provider:source_auto') != true,
            ),
          ),
        ],
      ],
    );

    Widget phantomKey(BuildContext context) => SizedBox(
      width: 72,
      child: Tooltip(
        message: store.preampPhantomAvailable == false
            ? '48V unavailable for this source'
            : pre.phantom
            ? '48V on'
            : '48V off',
        child: _ProcessingButton(
          label: '48V',
          active: pre.phantom,
          semanticsLabel: store.preampPhantomAvailable == false
              ? '48V unavailable for this source'
              : pre.phantom
              ? 'Turn off 48V'
              : 'Turn on 48V',
          onTap: store.supports('phantom')
              ? () => _confirmPhantom(context)
              : null,
        ),
      ),
    );

    final preampControls = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (store.paramApplies('gain')) ...[
          _InputPreampControl(
            store: store,
            leaf: 'gain',
            label: 'Gain',
            onFocus: onFocus,
          ),
          const SizedBox(height: 8),
        ],
        if (store.paramApplies('trim')) ...[
          LayoutBuilder(
            builder: (context, box) {
              // Keys share the trim row; only a very narrow card wraps 48V below.
              final wrap = box.maxWidth < AppDesign.narrowBreakpoint / 2;
              final phantom = store.paramApplies('phantom')
                  ? phantomKey(context)
                  : null;
              final polarity = _ProcessingButton(
                label: 'Ø',
                active: pre.invert,
                semanticsLabel: 'Invert polarity',
                onTap: store.supports('polarity') ? store.toggleInvert : null,
              );
              return Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  _InputPreampControl(
                    store: store,
                    leaf: 'trim',
                    label: 'Trim',
                    onFocus: onFocus,
                    trailing: phantom == null || wrap
                        ? polarity
                        : Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              polarity,
                              const SizedBox(width: AppDesign.spaceSm),
                              phantom,
                            ],
                          ),
                  ),
                  if (phantom != null && wrap) ...[
                    const SizedBox(height: AppDesign.spaceSm),
                    Align(alignment: Alignment.centerLeft, child: phantom),
                  ],
                ],
              );
            },
          ),
          const SizedBox(height: 8),
        ] else if (store.paramApplies('polarity')) ...[
          _InputToggleRow(
            label: 'Polarity',
            value: pre.invert ? 'Inverted' : 'Normal',
            active: pre.invert,
            enabled: store.supports('polarity'),
            buttonLabel: 'Ø',
            onTap: store.toggleInvert,
          ),
          const SizedBox(height: 8),
        ],
        if (store.paramApplies('provider:input_balance')) ...[
          _InputPreampControl(
            store: store,
            leaf: 'provider:input_balance',
            label: 'Input balance',
            inlineLabel: true,
            onFocus: onFocus,
          ),
          const SizedBox(height: 8),
        ],
        if (store.paramApplies('provider:width')) ...[
          _InputPreampControl(
            store: store,
            leaf: 'provider:width',
            label: 'Stereo width',
            section: 'Stereo',
            inlineLabel: true,
            onFocus: onFocus,
          ),
          const SizedBox(height: 8),
        ],
        if (store.paramApplies('phantom') && !store.paramApplies('trim'))
          Align(alignment: Alignment.centerLeft, child: phantomKey(context)),
      ],
    );

    final signalPathControls = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (store.hasDelay) ...[
          _InputDelayControl(store: store, onFocus: onFocus),
          if (store.inputInserts.isNotEmpty ||
              store.paramApplies('insert_on') ||
              store.paramApplies('insert_sel') ||
              store.paramApplies('provider:insert_position'))
            const SizedBox(height: 12),
        ],
        // Native delay leaves without a structured unit codec (X32
        // `delay/time` 0.3..500 ms, protocol reference v4.09-02): generic direct
        // control where the provider range proves valid, never a codec.
        if (!store.hasDelay && store.paramApplies('delay_ms')) ...[
          _InputPreampControl(
            store: store,
            leaf: 'delay_ms',
            label: 'Delay',
            inlineLabel: true,
            onFocus: onFocus,
            trailing: _ProcessingButton(
              label: 'On',
              active: store.paramBool('delay_on') == true,
              semanticsLabel: 'Delay enabled',
              onTap: store.supports('delay_on')
                  ? () => store.cmdParam(
                      'delay_on',
                      store.paramBool('delay_on') != true,
                    )
                  : null,
            ),
          ),
          const SizedBox(height: 12),
        ],
        if (store.inputInsert != null)
          _ProcessingButton(
            label: 'Insert',
            detail: store.inputInsert!.editable
                ? store.inputInsert!.label
                : store.inputInsert!.unavailableReason ??
                      store.inputInsert!.label,
            onTap: store.inputInsert!.editable
                ? () => _editInsert(context)
                : null,
          )
        else if (store.inputInserts.isNotEmpty)
          for (var i = 0; i < store.inputInserts.length; i++) ...[
            if (i > 0) const SizedBox(height: 8),
            Builder(
              builder: (context) {
                final control = store.inputInserts[i];
                return _ProcessingButton(
                  label: control.label,
                  detail: control.valueLabel,
                  onTap:
                      control.available &&
                          store.destinationControlIsCurrent(control)
                      ? () => showConsoleDialog<void>(
                          context,
                          builder: (_) => DestinationControlEditor(
                            changes: store,
                            accessEpoch: () => store.controlAccessEpoch,
                            isCurrent: store.destinationControlIsCurrent,
                            apply: store.setDestinationControl,
                            control: control,
                          ),
                        )
                      : null,
                );
              },
            ),
          ],
        // Provider-labelled simple insert controls supplement the richer surface.
        if (store.inputInserts.isEmpty && store.paramApplies('insert_on')) ...[
          _InputToggleRow(
            label: 'Insert',
            value: store.paramBool('insert_on') == true ? 'On' : 'Off',
            active: store.paramBool('insert_on') == true,
            enabled: store.supports('insert_on'),
            onTap: () => store.cmdParam(
              'insert_on',
              store.paramBool('insert_on') != true,
            ),
          ),
          if (store.paramApplies('insert_sel') ||
              store.paramApplies('provider:insert_position'))
            const SizedBox(height: 8),
        ],
        if (store.inputInserts.isEmpty)
          for (final (leaf, label) in [
            ('insert_sel', 'Insert source'),
            ('provider:insert_position', 'Insert position'),
          ])
            if (store.paramApplies(leaf) &&
                parameterChoices(store.paramMetadata(leaf)).isNotEmpty) ...[
              _ParameterChoices(
                store: store,
                leaf: leaf,
                label: label,
                fallback: 'Loading…',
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
        if (!wide) ...[
          Text(
            'Input',
            style: AppDesign.type(
              AppDesign.dialogTitle,
              weight: FontWeight.w600,
            ),
          ),
          const SizedBox(height: 12),
        ],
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
            child: _InputAssignments(
              store: store,
              wide: wide,
              onFocus: onFocus,
            ),
          ),
      ],
    );

    final sends = _InputSection(
      title: 'Sends',
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (store.sends.isEmpty)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 8),
              child: Text(
                'No sends available',
                style: consoleTextStyle(
                  context,
                  ConsoleTextRole.body,
                  tone: ConsoleTextTone.muted,
                ),
              ),
            ),
          if (store.supports('provider:send_tap')) ...[
            _ParameterChoices(
              store: store,
              leaf: 'provider:send_tap',
              label: 'Pre tap source',
              fallback: 'Loading…',
              compact: true,
              onChanged: (value) => store.cmdParam('provider:send_tap', value),
            ),
            if (store.sends.isNotEmpty) const SizedBox(height: 12),
          ],
          for (var i = 0; i < store.sends.length; i++) ...[
            if (i > 0) const SizedBox(height: AppDesign.spaceXs),
            _InputSendSurface(
              child: _ProcessingSend(
                store: store,
                send: store.sends[i],
                wide: wide,
                onFocus: onFocus,
              ),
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
  final String label, value, buttonLabel;
  final bool active, enabled;
  final VoidCallback onTap;
  const _InputToggleRow({
    required this.label,
    required this.value,
    required this.active,
    required this.enabled,
    required this.onTap,
    this.buttonLabel = 'On',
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
            label: buttonLabel,
            active: active,
            semanticsLabel: label,
            onTap: enabled ? onTap : null,
          ),
        ),
      ],
    );
  }
}

class _InputSendSurface extends StatelessWidget {
  final Widget child;
  const _InputSendSurface({required this.child});

  @override
  Widget build(BuildContext context) {
    return child;
  }
}

class _InputDelayControl extends StatelessWidget {
  final ChannelStore store;
  final ValueChanged<ChannelFocus> onFocus;
  const _InputDelayControl({required this.store, required this.onFocus});

  @override
  Widget build(BuildContext context) {
    final snapshot = store.delay;
    final epoch = store.connectionEpoch;
    final accessEpoch = store.controlAccessEpoch;
    final key = store.stripKey;
    bool current() =>
        snapshot != null &&
        store.connectionEpoch == epoch &&
        store.controlAccessEpoch == accessEpoch &&
        store.stripKey == key &&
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
        _ProcessingSlider(
          label: 'Delay',
          compact: true,
          inline: true,
          fillFromStart: true,
          solidFill: true,
          color: ConsolePalette.of(context).success,
          value: snapshot?.value ?? 0,
          min: snapshot?.min ?? 0,
          max: snapshot?.max ?? 1,
          text: snapshot == null ? 'Loading…' : readout(snapshot),
          enabled: snapshot?.editable == true,
          onFocus: focus,
          onChanged: (value) {
            apply(value);
            focus();
          },
          trailing: _ProcessingButton(
            label: 'On',
            active: store.paramBool('delay_on') == true,
            semanticsLabel: 'Delay enabled',
            onTap: store.supports('delay_on')
                ? () => store.cmdParam(
                    'delay_on',
                    store.paramBool('delay_on') != true,
                  )
                : null,
          ),
        ),
        const SizedBox(height: 7),
        _ParameterChoices(
          store: store,
          leaf: 'provider:delay_unit',
          label: 'Delay unit',
          fallback: 'Loading…',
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
  final bool inlineLabel;
  const _InputPreampControl({
    required this.store,
    required this.leaf,
    required this.label,
    required this.onFocus,
    this.section = 'Input',
    this.inlineLabel = false,
    this.trailing,
  });

  @override
  Widget build(BuildContext context) {
    final metadata = store.paramMetadata(leaf);
    final range = _inputRange(metadata);
    final value = store.paramNum(leaf);
    final unit = metadata?['unit'] as String? ?? '';
    String readout(double v) =>
        '${v.toStringAsFixed(1)}${unit.isEmpty ? '' : ' $unit'}';
    final enabled = store.supports(leaf) && value != null && range != null;
    final text =
        store.localAccessMessage(leaf) ??
        (!store.capabilitiesReady
            ? 'Loading…'
            : leaf == 'gain' && store.preampGainAvailable == false
            ? 'Unavailable for this source'
            : metadata == null
            ? 'Not supported'
            : value == null || !store.supports(leaf)
            ? 'Loading…'
            : range == null
            ? '${readout(value)}, range unavailable'
            : readout(value));
    void focusPreamp() {
      if (!enabled) return;
      onFocus(
        _parameterFocus(store, leaf, section, label, () {
          final live = store.paramNum(leaf);
          return live == null ? 'Loading…' : readout(live);
        }, (v) => store.setPreamp(leaf, v)),
      );
    }

    return _ProcessingSlider(
      label: label,
      compact: true,
      inline: inlineLabel,
      showLabel: inlineLabel,
      color: leaf == 'gain'
          ? ConsolePalette.of(context).mute
          : ConsolePalette.of(context).success,
      fillFromStart: true,
      solidFill: true,
      value: value ?? range?.min ?? 0,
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
      onChanged: (v) {
        store.setPreamp(leaf, v);
        focusPreamp();
      },
      trailing: trailing,
    );
  }
}
