part of '../settings.dart';

/// The title over a setting of the mixer.
String _mixerSetupGroup(DestinationControlVm head) => switch (head.surface) {
  'global' => head.destinationName,
  'output_link' || 'bus_link' || 'bus_link_state' => 'Bus links',
  'link_policy_state' || 'link_policy' => 'Link preferences',
  'usb_interface' => 'Audio / USB',
  'safe_levels' => 'Safe levels',
  'autosave' => 'Autosave',
  'clock_rate' => 'Clock',
  'midi_setup' => 'MIDI',
  'mute_behavior' => 'Mute behavior',
  _ => head.talkbackGesture ? head.destinationName : 'Automix',
};

class _MixerSetupDetail extends StatelessWidget {
  final SettingsStore store;
  const _MixerSetupDetail({required this.store});

  @override
  Widget build(BuildContext context) {
    if (!store.mixerConnected) {
      return const _Note('Connect to a mixer to view its setup.');
    }
    final controls = store.mixerSetupControls;
    final lanBlock = store.storedLan.lanUnavailable;
    if (controls.isEmpty && lanBlock != null) {
      return _Note(lanBlock);
    }
    // Put the live gesture first, keeping its settings with the same target.
    final groups = <(String, String), List<DestinationControlVm>>{};
    for (final control in [
      ...controls.where((c) => c.talkbackGesture),
      ...controls.where((c) => !c.talkbackGesture),
    ]) {
      final key = (
        control.surface,
        control.surface == 'global' || control.talkbackGesture
            ? control.target
            : '',
      );
      (groups[key] ??= []).add(control);
    }
    final actions = <String, List<SetupAction>>{};
    for (final action in store.setup.setupActions) {
      // Bus links keep their rows, which open the review.
      if (action.id != 'bus_link') (actions[action.group] ??= []).add(action);
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        ConsoleSections(children: [MixerIdentityRow(store: store.mixerName)]),
        for (final group in groups.values) ...[
          _section(context, group, first: false),
          if (group.first.surface == 'clock_rate')
            const _Note('Mute Main LR before changing the sample rate.'),
        ],
        for (final MapEntry(key: name, value: group) in actions.entries)
          _Section(
            title: name,
            children: [
              for (final action in group)
                if (action.unavailable ?? store.setup.setupUnavailable
                    case final String reason)
                  _PrefRow(
                    label: action.label,
                    desc: reason,
                    trailing: const _ValueText('Unavailable'),
                  )
                else
                  _ActionRow(
                    label: action.label,
                    onTap: () => showSetupAction(context, store.setup, action),
                  ),
            ],
          ),
        if (store.storedLan.lanOffered) _Section(
          title: 'Network',
          children: [
            _ActionRow(
              label: 'Stored LAN settings',
              desc: lanBlock,
              onTap: () => showStoredLan(context, store.storedLan),
            ),
          ],
        ),
      ],
    );
  }

  Widget _section(
    BuildContext context,
    List<DestinationControlVm> group, {
    required bool first,
  }) {
    final head = group.first;
    final title = _mixerSetupGroup(head);
    final routes = group
        .where(
          (c) =>
              head.talkbackGesture &&
              !c.talkbackGesture &&
              !c.readOnly &&
              c.label.startsWith('Assign ') &&
              _binary(c),
        )
        .toList();
    return _Section(
      first: first,
      title: title,
      children: [
        for (final control in group)
          if (control.talkbackGesture)
            _TalkbackSurface(
              key: ValueKey((control.target, control.id)),
              store: store,
              control: control,
            )
          else if (!routes.contains(control))
            _row(context, control, title),
        if (routes.isNotEmpty) _routes(context, routes),
      ],
    );
  }

  // Use the supplied choices. Some controls encode On as zero.
  bool _binary(DestinationControlVm control) =>
      control.choices.length == 2 &&
      control.choices.map((c) => c.label).toSet().containsAll({'Off', 'On'});

  Future<void> _apply(
    BuildContext context,
    DestinationControlVm control,
    double value,
    int epoch,
  ) async {
    if (!context.mounted || value == control.value) return;
    if (store.controlAccessEpoch != epoch ||
        !store.mixerSetupControlIsCurrent(control)) {
      InlineFeedbackScope.show(context, 'Setting changed. Try again.');
      return;
    }
    final error = await store.setMixerSetupControl(control, value);
    if (error != null && context.mounted) {
      InlineFeedbackScope.show(context, error);
    }
  }

  Widget _routes(BuildContext context, List<DestinationControlVm> routes) {
    final p = ConsolePalette.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const Padding(
          padding: EdgeInsets.symmetric(
            horizontal: AppDesign.spaceMd,
            vertical: AppDesign.spaceSm,
          ),
          child: ConsoleText('Send to', role: ConsoleTextRole.controlLabel),
        ),
        ColoredBox(color: p.line, child: const SizedBox(height: 1)),
        LayoutBuilder(
          builder: (context, box) => ConsoleSectionGrid(
            columns:
                (box.maxWidth /
                        MediaQuery.textScalerOf(context)
                            .scale(AppDesign.inlineLabelWidth))
                    .floor()
                    .clamp(1, routes.length),
            height: ConsoleSectionRow.heightOf(context),
            children: [for (final route in routes) _routeKey(context, route)],
          ),
        ),
      ],
    );
  }

  Widget _routeKey(BuildContext context, DestinationControlVm route) {
    final on = route.valueLabel == 'On';
    final known = route.authority == 'verified' && route.valueLabel != null;
    return ConsoleKey(
      section: true,
      horizontalPadding: AppDesign.spaceXs,
      label: route.label.substring('Assign '.length),
      semanticLabel: '${route.destinationName}, ${route.label}',
      toggle: known,
      on: known && on,
      icon: !known
          ? Icons.help_outline
          : on
          ? Icons.check
          : null,
      unavailableReason: 'Check mixer access and connection.',
      onPressed: known && store.mixerSetupControlIsCurrent(route)
          ? () => _apply(
              context,
              route,
              route.choices.firstWhere((c) => c.value != route.value).value,
              store.controlAccessEpoch,
            )
          : null,
    );
  }

  Widget _row(
    BuildContext context,
    DestinationControlVm control,
    String title,
  ) {
    final raw = control.surface == 'output_link'
        ? control.targetLabel
        : control.label;
    final label = raw.toLowerCase().startsWith('${title.toLowerCase()} ')
        ? raw.substring(title.length + 1)
        : raw;
    final value = control.valueLabel ?? 'Unavailable';
    if (control.readOnly ||
        control.surface == 'bus_link_state' ||
        control.surface == 'link_policy_state') {
      return _PrefRow(label: label, trailing: _ValueText(value));
    }
    final enabled = store.mixerSetupControlIsCurrent(control);
    final binary = _binary(control);
    final review = control.surface == 'bus_link'
        ? store.setup.setupActions
              .where((a) => a.id == 'bus_link' && a.unavailable == null)
              .firstOrNull
        : null;
    if (control.value != null && (binary || review != null)) {
      final reason = enabled ? null : 'Check mixer access and connection.';
      return _PrefRow(
        label: label.isEmpty
            ? raw
            : label[0].toUpperCase() + label.substring(1),
        trailing: Semantics(
          hint: reason,
          child: ConsoleReasonTap(
            reason: reason,
            child: ConsoleSwitch(
              label: '$title, $label',
              value: binary ? value == 'On' : control.value == 1,
              onChanged: !enabled
                  ? null
                  : review != null
                  ? (_) => showSetupAction(
                      context,
                      store.setup,
                      review,
                      values: {
                        'pair': control.id,
                        'linked': '${control.value != 1}',
                      },
                    )
                  : (on) => _switch(context, control, '$title, $label', on),
            ),
          ),
        ),
      );
    }
    final menu =
        control.surface == 'global' && !binary && control.choices.isNotEmpty;
    return LayoutBuilder(
      builder: (context, box) => _PrefRow(
        label: label.isEmpty
            ? raw
            : label[0].toUpperCase() + label.substring(1),
        trailing: Builder(
          builder: (anchor) => ConstrainedBox(
            constraints: BoxConstraints(
              maxWidth:
                  (box.maxWidth -
                          AppDesign.inlineLabelWidth -
                          AppDesign.spaceLg * 2)
                      .clamp(AppDesign.touchTarget, AppDesign.selectMaxWidth),
            ),
            child: ConsoleKey(
              label: value,
              semanticLabel: '$title, $label, $value',
              trailing: menu ? const Icon(Icons.expand_more) : null,
              unavailableReason: 'Check mixer access and connection.',
              onPressed: !enabled
                  ? null
                  : menu
                  ? () => _choose(anchor, control)
                  : () => showConsoleDialog<void>(
                      context,
                      builder: (_) => DestinationControlEditor(
                        changes: store,
                        accessEpoch: () => store.controlAccessEpoch,
                        isCurrent: store.mixerSetupControlIsCurrent,
                        apply: store.setMixerSetupControl,
                        control: control,
                      ),
                    ),
            ),
          ),
        ),
      ),
    );
  }

  /// These change the whole mixer, so they ask first. The switch moves when
  /// the mixer has the new value.
  Future<void> _switch(
    BuildContext context,
    DestinationControlVm control,
    String name,
    bool on,
  ) async {
    final epoch = store.controlAccessEpoch;
    final target = control.choices.firstWhere(
      (choice) => choice.label == (on ? 'On' : 'Off'),
    );
    final confirmed = await showConsoleConfirmation(
      context,
      title: name,
      message: control.description,
      confirmLabel: on ? 'Turn on' : 'Turn off',
    );
    if (confirmed && context.mounted) {
      await _apply(context, control, target.value, epoch);
    }
  }

  Future<void> _choose(
    BuildContext anchor,
    DestinationControlVm control,
  ) async {
    final epoch = store.controlAccessEpoch;
    final choice = await showAnchoredMenu<double>(anchor, [
      for (final option in control.choices)
        CheckedPopupMenuItem(
          value: option.value,
          checked: control.value == option.value,
          height: AppDesign.controlHeight,
          child: Text(option.label),
        ),
    ]);
    if (choice != null && anchor.mounted) {
      await _apply(anchor, control, choice, epoch);
    }
  }
}
