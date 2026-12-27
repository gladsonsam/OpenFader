part of 'channel.dart';

/// What the rows of the Input page open.
enum _InputPart { source, insert, delay, automix, taps, pans }

class _InputTab extends StatelessWidget {
  final ChannelStore store;
  final ValueChanged<ChannelFocus> onFocus;

  /// Only this part, for a panel over the page.
  final _InputPart? part;

  /// The height of the page without scrolling.
  final double height;

  /// As in [ChannelPage].
  final List<NamedStrips> Function()? strips;
  const _InputTab({
    required this.store,
    required this.onFocus,
    this.part,
    this.height = 0,
    this.strips,
  });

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
                  ? 'The channel, source or connection changed. Open this again.'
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
    // Of the bars and keys of the page.
    final large = height >= AppDesign.tallHeight;
    final rowHeight = large
        ? AppDesign.controlHeight * 1.5
        : height >= AppDesign.shortHeight
        ? AppDesign.controlHeight + AppDesign.spaceSm
        : AppDesign.controlHeight;
    final barHeight = ConsoleSlider.barHeight(rowHeight);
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
        height: part == null ? barHeight : null,
        unavailableReason: 'The input cannot be chosen here.',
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
                ? '48V cannot be changed on linked inputs'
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

    Widget phantomKey(BuildContext context) => Semantics(
        hint:
            phantomReason ??
            (phantom == null
                ? 'Waiting for 48V'
                : phantom
                ? '48V on'
                : '48V off'),
        child: ConsoleKey(
          label: '48V',
          expand: true,
          height: barHeight,
          horizontalPadding: 0,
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
      child: Semantics(
        hint: pre.invert ? 'Polarity inverted' : 'Polarity normal',
        child: ConsoleKey(
          label: 'Ø',
          expand: true,
          height: barHeight,
          horizontalPadding: 0,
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
    final ValueChanged<BuildContext>? openSource = sourceParts
        ? (context) => _open(context, 'Source', _InputPart.source)
        : switch (store.inputSourcePatches) {
            [final patch] =>
              patch.editable && patch.choices.isNotEmpty
                  ? (anchor) => _pickSource(anchor, patch)
                  : null,
            [] => null,
            _ => _editSources,
          };

    final sourceName = src.named ? src.srcName : 'Choose';
    final nameWidth = _namesWidth(context, const [
      'Source',
      'Balance',
    ], large);
    // Each key stands beside a level. One without a level has its own row.
    final keys = <Widget>[
      if (hasPhantom) phantomKey(context),
      if (store.paramApplies('polarity')) polarityKey,
      if (store.paramApplies('provider:hiz'))
        ConsoleKey(
          label: 'Hi-Z',
          expand: true,
          height: barHeight,
          horizontalPadding: 0,
          toggle: true,
          on: store.paramBool('provider:hiz') == true,
          semanticLabel: 'Instrument input',
          onPressed: store.supports('provider:hiz')
              ? () => store.cmdParam(
                  'provider:hiz', store.paramBool('provider:hiz') != true)
              : null,
        ),
    ];
    final matching =
        preampScope != null &&
        preampScope.editable &&
        preampScope.gainMatch.isNotEmpty;
    final levels = [
      if (hasGain && !matching)
        ('gain', 'Gain', gainLabel),
      if (store.paramApplies('trim'))
        (
          'trim',
          'Trim',
          trimLabel is String && trimLabel.isNotEmpty && trimLabel != 'trim'
              ? trimLabel
              : 'Trim',
        ),
      if (store.paramApplies('provider:input_balance'))
        ('provider:input_balance', 'Balance', 'Input balance'),
      if (store.paramApplies('provider:width'))
        ('provider:width', 'Width', 'Stereo width'),
    ];
    final shared = pair != null
        ? 'With $pair'
        : (preampScope?.consumers.length ?? 0) > 1
        ? 'For ${preampScope!.consumers.length} channels'
        : null;
    final preampControls = <Widget>[
      if (sourceParts ||
          choosesSource && (openSource != null || src.named))
        SizedBox(
          height: rowHeight,
          child: Row(
            spacing: AppDesign.spaceSm,
            children: [
              ConsoleRowName(
                'Source',
                width: nameWidth,
                role: ConsoleSlider.nameRole(large),
              ),
              if (store.paramApplies('source_select')) ...[
                sourceKeyControl(0, 'A'),
                sourceKeyControl(1, 'B'),
              ],
              Expanded(
                child: openSource == null
                    ? ConsoleText(
                        sourceName,
                        role: ConsoleTextRole.controlLabel,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      )
                    : Builder(
                        builder: (anchor) => _ValueKey(
                          label: 'Source',
                          value: sourceName,
                          height: barHeight,
                          onTap: () => openSource(anchor),
                        ),
                      ),
              ),
            ],
          ),
        ),
      if (hasGain && matching)
        _ProcessingButton(
          label: 'Match gain',
          detail:
              '${preampScope.gainMatch.length} preamps · '
              '${preampScope.consumers.join(' · ')}',
          onTap: store.supports('gain')
              ? () => _matchGain(context, preampScope)
              : null,
        ),
      for (final (index, (leaf, name, full)) in levels.indexed) ...[
        SizedBox(
          height: rowHeight,
          child: _InputPreampControl(
            store: store,
            leaf: leaf,
            label: name,
            fullLabel: full,
            section: leaf == 'provider:width' ? 'Stereo' : 'Input',
            onFocus: onFocus,
            nameWidth: nameWidth,
            large: large,
            trailing: keys.isEmpty
                ? null
                : SizedBox(
                    width: AppDesign.touchTarget,
                    child: index < keys.length ? keys[index] : null,
                  ),
          ),
        ),
        if (leaf == 'gain' && shared != null)
          Padding(
            padding: EdgeInsets.only(
              left: nameWidth + AppDesign.spaceSm,
              bottom: AppDesign.spaceSm,
            ),
            child: ConsoleText(
              shared,
              role: ConsoleTextRole.caption,
              tone: ConsoleTextTone.muted,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
      ],
      if (keys.length > levels.length)
        SizedBox(
          height: rowHeight,
          child: Row(
            spacing: AppDesign.spaceSm,
            children: [
              if (levels.isNotEmpty) SizedBox(width: nameWidth),
              for (final key in keys.skip(levels.length)) Expanded(child: key),
            ],
          ),
        ),
      if (reading && hasGain)
        const ConsoleText(
          'Reading the preamp',
          role: ConsoleTextRole.caption,
          tone: ConsoleTextTone.muted,
          maxLines: 2,
          overflow: TextOverflow.ellipsis,
        ),
    ];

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
    Widget pans() {
      final rows = [
        for (final send in store.sends)
          if (store.supports('send${send.slot}_pan')) send,
      ];
      final names = _namesWidth(context, [
        for (final row in rows) row.destName,
      ], large);
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          for (final send in rows)
            _ProcessingSend(
              store: store,
              send: send,
              onFocus: onFocus,
              nameWidth: names,
              height: rowHeight,
              large: large,
              panOnly: true,
            ),
        ],
      );
    }

    switch (part) {
      case _InputPart.source:
        return sourceControls(context);
      case _InputPart.insert:
        return insert();
      case _InputPart.delay:
        return delay();
      case _InputPart.automix:
        return _InputAutomix(store: store, onFocus: onFocus);
      case _InputPart.taps:
        return taps();
      case _InputPart.pans:
        return pans();
      case null:
    }

    if (store.supports('provider:send_tap') ||
        store.sends.any((send) => _ProcessingSend.hasTaps(store, send))) {
      more.add(
        ConsoleMoreAction(
          'Send points',
          Icons.alt_route,
          (context) => _open(context, 'Send points', _InputPart.taps),
        ),
      );
    }
    final panned = store.sends.any(
      (send) => store.supports('send${send.slot}_pan'),
    );
    if (panned && !wide) {
      more.add(
        ConsoleMoreAction(
          'Send pan',
          Icons.swap_horiz,
          (context) => _open(context, 'Send pan', _InputPart.pans),
        ),
      );
    }
    Widget cell(String label, String value, _InputPart part) => Expanded(
      child: _SetupCell(
        label,
        value.isEmpty ? '–' : value,
        (context) => _open(context, label, part),
      ),
    );
    final setup = <Widget>[
      if (hasInsert)
        cell(
          twoInserts ? 'Inserts' : 'Insert',
          _insertSummary(),
          _InputPart.insert,
        ),
      if (store.hasDelay || store.paramApplies('delay_ms'))
        Expanded(
          child: ListenableBuilder(
            listenable: store.valueChangesOf('delay_ms'),
            builder: (context, _) => _SetupCell(
              'Delay',
              _delaySummary(),
              (context) => _open(context, 'Delay', _InputPart.delay),
            ),
          ),
        ),
      if (_InputAutomix.exists(store))
        cell('Automix', _InputAutomix.summary(store), _InputPart.automix),
    ];
    final setupRow = setup.isEmpty && more.isEmpty
        ? null
        : ConsoleSectionRow(
            height: ConsoleSectionRow.twoLinesOf(context),
            children: [
              if (setup.isEmpty) const Spacer(),
              ...setup,
              if (more.isNotEmpty)
                SizedBox(
                  width: AppDesign.controlHeight,
                  child: Center(child: ConsoleMoreKey(actions: more)),
                ),
            ],
          );
    Widget body(List<Widget> children) => Padding(
      padding: AppDesign.panelPadding,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: children,
      ),
    );
    final preamp = preampControls.isEmpty ? null : body(preampControls);
    final groups = _InputGroups.exists(store)
        ? body([
            _InputGroups(
              store: store,
              nameWidth: nameWidth,
              rowHeight: rowHeight,
              large: large,
            ),
          ])
        : null;
    final empty = preamp == null && groups == null && setupRow == null;
    Widget surfaces(List<Widget> children) => Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: children,
    );

    if (store.sends.isEmpty) {
      // A DCA is there for its channels.
      final group = store.groupAssignment;
      final members = group == null
          ? const <NamedStrip>[]
          : GroupChannels.of(store, group, strips?.call() ?? const []);
      if (members.isNotEmpty) {
        return surfaces([
          if (!empty) ConsoleSections(children: [?preamp, ?groups, ?setupRow]),
          GroupChannels(store: store, id: group!, strips: members),
        ]);
      }
      return empty
          ? Padding(
              padding: const EdgeInsets.all(AppDesign.spaceLg),
              child: ConsoleText(
                store.capabilitiesReady
                    ? 'Only a fader on this channel'
                    : 'Reading the mixer',
                role: ConsoleTextRole.body,
                tone: ConsoleTextTone.muted,
                textAlign: TextAlign.center,
              ),
            )
          // Ends with its content, however tall the page is.
          : Align(
              alignment: Alignment.topCenter,
              child: ConsoleSections(children: [?preamp, ?groups, ?setupRow]),
            );
    }
    const edges = (AppDesign.spaceXs + 1) * 2;
    // Rows as high as those of the input levels, closer together where the
    // list would not fit. A long list scrolls.
    Widget sends(double room) {
      final rows = store.sends;
      final share = (room - edges) / rows.length;
      final roomy =
          rowHeight * rows.length + (AppDesign.spaceMd + 1) * 2 <= room;
      final height = share >= AppDesign.touchTarget
          ? math.min(share, rowHeight)
          : ConsoleDensity.of(context).largeTargets
          ? AppDesign.controlHeight
          : AppDesign.touchTarget;
      final names = _namesWidth(context, [
        for (final row in rows) row.destName,
      ], large);
      return Padding(
        padding: EdgeInsets.symmetric(
          horizontal: AppDesign.spaceMd,
          vertical: roomy ? AppDesign.spaceMd : AppDesign.spaceXs,
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            for (final send in rows)
              _ProcessingSend(
                store: store,
                send: send,
                onFocus: onFocus,
                nameWidth: names,
                height: height,
                large: large,
                panRoom: panned && wide,
                keyRoom: rows.any(
                  (row) =>
                      row.canMute ||
                      store
                              .linkedEditContext('send${row.slot}_level')
                              ?.paired ==
                          true,
                ),
              ),
          ],
        ),
      );
    }

    if (!wide) {
      return surfaces([
        if (preamp != null) ConsoleSections(children: [preamp]),
        ConsoleSections(children: [sends(0)]),
        if (groups != null || setupRow != null)
          ConsoleSections(children: [?groups, ?setupRow]),
      ]);
    }
    final small =
        MediaQuery.sizeOf(context).width < AppDesign.settingsSidebarBreakpoint;
    // A menu alone does not take half of the page.
    final beside = preamp != null || groups != null || setup.isNotEmpty;
    // Both halves keep the height of the page. Each scrolls by itself.
    return SizedBox(
      height: height,
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: AppDesign.spaceMd,
        children: [
          if (beside)
            Expanded(
              // A small page still needs a bar with a number at the left.
              flex: small ? 9 : 5,
              child: _InputHalf(
                top: ConsoleSectionColumn(children: [?preamp, ?groups]),
                bottom: setupRow,
              ),
            ),
          Expanded(
            flex: small ? 11 : 8,
            child: _InputHalf(
              top: sends(height),
              bottom: beside ? null : setupRow,
            ),
          ),
        ],
      ),
    );
  }

  /// Room for the longest of these names, up to a limit.
  static double _namesWidth(
    BuildContext context,
    List<String> names,
    bool large,
  ) {
    final style = DefaultTextStyle.of(
      context,
    ).style.merge(consoleTextStyle(context, ConsoleSlider.nameRole(large)));
    final scaler = MediaQuery.textScalerOf(context);
    var width = AppDesign.touchTarget + AppDesign.spaceSm;
    for (final name in names) {
      final text = TextPainter(
        text: TextSpan(text: name, style: style),
        textDirection: TextDirection.ltr,
        textScaler: scaler,
        maxLines: 1,
      )..layout();
      width = math.max(width, text.width.ceilToDouble() + 1);
      text.dispose();
    }
    return math.min(width, scaler.scale(AppDesign.inlineLabelWidth) * (large ? 1.5 : 1));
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
/// One half of the page. [bottom] stays in view while [top] scrolls.
class _InputHalf extends StatelessWidget {
  final Widget top;
  final Widget? bottom;
  const _InputHalf({required this.top, this.bottom});

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) => ConsoleSections(
      children: [
        SizedBox(
          height:
              box.maxHeight -
              (bottom == null
                  ? 0
                  : ConsoleSectionRow.twoLinesOf(context) + 1),
          child: SingleChildScrollView(primary: false, child: top),
        ),
        ?bottom,
      ],
    ),
  );
}

/// A small name over its value. A tap opens it.
class _SetupCell extends StatelessWidget {
  final String label, value;
  final ValueChanged<BuildContext>? onPressed;
  const _SetupCell(this.label, this.value, this.onPressed);

  @override
  Widget build(BuildContext context) => Semantics(
    button: onPressed != null,
    label: label,
    value: value,
    excludeSemantics: true,
    onTap: onPressed == null ? null : () => onPressed!(context),
    child: InkWell(
      onTap: onPressed == null ? null : () => onPressed!(context),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
        child: Column(
          mainAxisAlignment: MainAxisAlignment.center,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            ConsoleText(
              label,
              role: ConsoleTextRole.caption,
              tone: ConsoleTextTone.muted,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
            ConsoleText(
              value,
              role: ConsoleTextRole.controlLabel,
              weight: FontWeight.w500,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ],
        ),
      ),
    ),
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

  /// Of a thick bar, instead of [headed]. Null for no bar.
  final double? nameWidth;
  final bool large;

  /// What it is called where [label] is too short.
  final String? fullLabel;

  const _InputPreampControl({
    required this.store,
    required this.leaf,
    required this.label,
    required this.onFocus,
    this.section = 'Input',
    this.trailing,
    this.headed = true,
    this.nameWidth,
    this.large = false,
    this.fullLabel,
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
    String readout(double v) {
      if (unit == 'Hz' && increment == null) {
        return v >= 1000
            ? '${(v / 1000).toStringAsFixed(2)} kHz'
            : '${v.toStringAsFixed(0)} Hz';
      }
      return '${v.toStringAsFixed(increment?.decimals ?? 1)}${unit.isEmpty ? '' : ' $unit'}';
    }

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
    bool same() =>
        stage == store.inputStageContext(leaf) &&
        (scope == null ||
            scope.context == store.preampScope?.context &&
                scope.gain == store.preampScope?.gain);
    void focusPreamp([double? dragged]) {
      if (!enabled) return;
      var held = dragged;
      onFocus(
        _parameterFocus(
          store,
          leaf,
          section,
          fullLabel ?? label,
          () {
            // A drag that lost its input or its place was never sent.
            if (!same() || !store.supports(leaf)) held = null;
            if (held case final value?) return readout(value);
            final live = store.sentParam(leaf)?.value ?? store.paramNum(leaf);
            return live == null ? '–' : readout(live);
          },
          (v) => store.setPreamp(leaf, v),
          increment: increment,
        ),
      );
    }

    void commit(double v) {
      if (!same()) return;
      store.setPreamp(leaf, increment?.snap(v) ?? v);
      // The value in the bar follows by itself, but not one that was dragged.
      if (release) focusPreamp();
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
      semanticLabel: fullLabel,
      bar: nameWidth != null,
      nameWidth: nameWidth ?? 0,
      large: large,
      headed: headed,
      scale: headed ? increment : null,
      format: (v) => readout(increment?.snap(v) ?? v),
      color: headed ? null : palette.success,
      fillFromStart: !headed || leaf == 'gain' || leaf == 'provider:width',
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
      // Nothing was sent yet, and the bar shows the value again.
      onChangeCancel: release ? focusPreamp : null,
      trailing: trailing,
    );
  }
}
