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
  _ => 'Automix',
};

class _MixerSetupDetail extends StatelessWidget {
  final SettingsStore store;
  const _MixerSetupDetail({required this.store});

  @override
  Widget build(BuildContext context) {
    final kept = store.keptMixerSetup;
    if (!store.mixerConnected && kept == null) {
      return const _Note('Connect to a mixer to view its setup.');
    }
    final controls = kept?.controls ?? store.mixerSetupControls;
    final lanBlock = store.storedLan.lanUnavailable;
    final groups = <(String, String), List<DestinationControlVm>>{};
    for (final control in controls) {
      if (_shownOnly(control) && control.valueLabel == null) continue;
      final key = (
        control.surface,
        control.surface == 'global' ? control.target : '',
      );
      (groups[key] ??= []).add(control);
    }
    final actions = <String, List<SetupAction>>{};
    for (final action in _actions) {
      // Bus links keep their rows, which open the review.
      if (action.id != 'bus_link' && action.unavailable == null) {
        (actions[action.group] ??= []).add(action);
      }
    }
    final page = _Sections(
      children: [
        ConsoleSections(
          children: [
            MixerIdentityRow(
              store: store.mixerName,
              kept: kept == null
                  ? null
                  : (name: kept.name, model: kept.model, renames: kept.renames),
            ),
          ],
        ),
        for (final group in groups.values) _section(context, group),
        for (final MapEntry(key: name, value: group) in actions.entries)
          _Section(
            title: name,
            children: [
              _Keys(
                children: [
                  for (final action in group)
                    _ActionRow(
                      label: action.label,
                      unavailableReason: store.setup.setupUnavailable,
                      onTap: () =>
                          showSetupAction(context, store.setup, action),
                    ),
                ],
              ),
            ],
          ),
        if (kept?.lan ?? store.storedLan.lanOffered)
          _Section(
            title: 'Network',
            children: [
              _ActionRow(
                label: 'Stored LAN settings',
                unavailableReason: lanBlock,
                onTap: () => showStoredLan(context, store.storedLan),
              ),
            ],
          ),
      ],
    );
    // As it was left, until the mixer is back.
    return Opacity(
      opacity: kept == null ? 1 : AppDesign.lastKnownOpacity,
      child: page,
    );
  }

  List<SetupAction> get _actions =>
      store.keptMixerSetup?.actions ?? store.setup.setupActions;

  Widget _section(BuildContext context, List<DestinationControlVm> group) {
    final head = group.first;
    final title = _mixerSetupGroup(head);
    // A setting with the name of its group needs no second one.
    if (group.length == 1 &&
        _name(head, title).toLowerCase() == title.toLowerCase()) {
      return _Section(
        title: title,
        end: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: AppDesign.selectMaxWidth),
          child: _control(context, head, title),
        ),
      );
    }
    return _Section(
      title: title,
      note: head.surface == 'clock_rate'
          ? 'Mute Main LR before changing the sample rate.'
          : null,
      children: [for (final control in group) _row(context, control, title)],
    );
  }

  /// Has a value to read and nothing to set.
  static bool _shownOnly(DestinationControlVm control) =>
      control.readOnly ||
      control.surface == 'bus_link_state' ||
      control.surface == 'link_policy_state';

  /// The name of a setting under [title], without the words both have.
  static String _name(DestinationControlVm control, String title) {
    final raw = control.surface == 'output_link'
        ? control.targetLabel
        : control.label;
    final label = raw.toLowerCase().startsWith('${title.toLowerCase()} ')
        ? raw.substring(title.length + 1)
        : raw;
    return label.isEmpty ? raw : label[0].toUpperCase() + label.substring(1);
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

  Widget _row(
    BuildContext context,
    DestinationControlVm control,
    String title,
  ) => LayoutBuilder(
    builder: (context, box) => _PrefRow(
      label: _name(control, title),
      trailing: ConstrainedBox(
        constraints: BoxConstraints(
          maxWidth:
              (box.maxWidth -
                      AppDesign.inlineLabelWidth -
                      AppDesign.spaceLg * 2)
                  .clamp(AppDesign.touchTarget, AppDesign.selectMaxWidth),
        ),
        child: _control(context, control, title),
      ),
    ),
  );

  Widget _control(
    BuildContext context,
    DestinationControlVm control,
    String title,
  ) {
    final label = _name(control, title);
    final value = control.valueLabel ?? '–';
    if (_shownOnly(control)) return _ValueText(value);
    final enabled = store.mixerSetupControlIsCurrent(control);
    final binary = _binary(control);
    final review = control.surface == 'bus_link'
        ? _actions
              .where((a) => a.id == 'bus_link' && a.unavailable == null)
              .firstOrNull
        : null;
    if (control.value != null && (binary || review != null)) {
      final reason = enabled
          ? null
          : store.setup.setupUnavailable ?? 'Not ready yet.';
      return Semantics(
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
      );
    }
    final menu =
        control.surface == 'global' && !binary && control.choices.isNotEmpty;
    return Builder(
      builder: (anchor) => ConsoleKey(
        label: value,
        semanticLabel: '$title, $label, $value',
        trailing: menu ? const ConsoleSelectArrow() : null,
        unavailableReason: store.setup.setupUnavailable ?? 'Not ready yet.',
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
