part of '../settings.dart';

/// The name of the row that has a setting of the mixer.
String _mixerSetupGroup(DestinationControlVm head) => switch (head.surface) {
  'global' => head.destinationName,
  'output_link' || 'bus_link' || 'bus_link_state' => 'Bus links',
  'link_policy_state' || 'link_policy' => 'Link preferences',
  'usb_interface' => 'USB interface',
  'autosave' => 'Autosave',
  'clock_rate' => 'Sample rate',
  'midi_setup' => 'MIDI',
  'mute_behavior' || 'safe_levels' => 'Mutes',
  _ => 'Automix',
};

/// Settings and reviewed changes in one row.
class _SetupGroup {
  final String title;
  final controls = <DestinationControlVm>[];
  final actions = <SetupAction>[];
  _SetupGroup(this.title);

  /// Other names for what is in it.
  String get words => {
    for (final control in controls) ...[
      control.label,
      control.targetLabel,
      control.surface.replaceAll('_', ' '),
    ],
  }.join(' ');
}

/// What the mixer can set, or what the one that is away could.
Map<String, _SetupGroup> _setupGroups(SettingsStore store) {
  final kept = store.keptMixerSetup;
  final groups = <String, _SetupGroup>{};
  if (!store.mixerConnected && kept == null) return groups;
  _SetupGroup of(String title) => groups[title] ??= _SetupGroup(title);
  for (final control in kept?.controls ?? store.mixerSetupControls) {
    if (_MixerDetail._shownOnly(control) && control.valueLabel == null) {
      continue;
    }
    of(_mixerSetupGroup(control)).controls.add(control);
  }
  for (final action in kept?.actions ?? store.setup.setupActions) {
    // Bus links keep their keys, which open the review.
    if (action.id != 'bus_link' && action.unavailable == null) {
      of(action.group).actions.add(action);
    }
  }
  return groups;
}

/// The mixer that is open, and what this device may do with it.
class _MixerDetail extends StatelessWidget {
  final SettingsStore store;
  final List<SettingsLink> links;

  /// This device may set up the mixer.
  final bool setup;
  final ValueChanged<SettingsSection> onOpen;
  const _MixerDetail({
    required this.store,
    required this.links,
    required this.setup,
    required this.onOpen,
  });

  @override
  Widget build(BuildContext context) {
    final limits = store.accessLimits;
    final blocked = limits.blockedAccess.length;
    final kept = store.keptMixerSetup;
    final known = setup && (store.mixerConnected || kept != null);
    final groups = known ? _setupGroups(store).values : const <_SetupGroup>[];
    final lan = known && (kept?.lan ?? store.storedLan.lanOffered);
    // As it was left, until the mixer is back.
    ConsoleFormRow ofMixer(String label, List<Widget> keys) =>
        ConsoleFormRow(label, keys, dim: kept != null);
    ConsoleFormRow row(_SetupGroup group) => ofMixer(group.title, [
      for (final control in group.controls)
        ..._control(context, control, group),
      for (final action in group.actions)
        _Key(
          action.label,
          unavailableReason: store.setup.setupUnavailable,
          onTap: (_) => showSetupAction(context, store.setup, action),
        ),
    ]);
    return _Form([
      if (known) ofMixer('Mixer name', [_name(context, kept)]),
      ConsoleFormRow('Access limits', [
        _Key(
          'Access limits, open',
          label: limits.accessLocked
              ? 'Locked'
              : blocked == 0
              ? 'Off'
              : '$blocked on',
          trailing: Icons.chevron_right,
          onTap: (_) => onOpen(SettingsSection.access),
        ),
      ]),
      for (final link in links)
        if (link.row == SettingsLinkPlace.mixer)
          ConsoleFormRow(link.label, [
            _Key(
              '${link.label}, open',
              label: 'Open',
              trailing: Icons.chevron_right,
              onTap: (_) => link.onOpen(),
            ),
          ]),
      for (final group in groups)
        if (group.controls.isNotEmpty) row(group),
      if (lan)
        ofMixer('LAN', [
          _Key(
            'Stored LAN settings',
            label: 'Stored settings',
            unavailableReason: store.storedLan.lanUnavailable,
            onTap: (_) => showStoredLan(context, store.storedLan),
          ),
        ]),
      for (final group in groups)
        if (group.controls.isEmpty) row(group),
    ]);
  }

  Widget _name(BuildContext context, KeptMixerSetup? kept) {
    final names = store.mixerName;
    final read = kept?.name ?? names.currentMixerName;
    final model = kept?.model ?? names.currentMixerModel;
    final name = read.isNotEmpty
        ? read
        : model.isNotEmpty
        ? model
        : '–';
    if (!(kept?.renames ?? names.mixerNameOffered)) return _Value(name);
    return _Key(
      'Rename mixer',
      label: name,
      trailing: Icons.edit_outlined,
      unavailableReason: kept != null
          ? 'Not connected'
          : names.mixerNameUnavailable,
      onTap: (_) => showMixerName(context, names),
    );
  }

  List<SetupAction> get _actions =>
      store.keptMixerSetup?.actions ?? store.setup.setupActions;

  /// Has a value to read and nothing to set.
  static bool _shownOnly(DestinationControlVm control) =>
      control.readOnly ||
      control.surface == 'bus_link_state' ||
      control.surface == 'link_policy_state';

  /// The name of a setting under [title], without the words both have.
  static String _short(DestinationControlVm control, String title) {
    if (control.surface == 'safe_levels') return 'At power-on';
    final raw = control.surface == 'output_link'
        ? control.targetLabel
        : control.label;
    final label = raw.toLowerCase().startsWith('${title.toLowerCase()} ')
        ? raw.substring(title.length + 1)
        : raw;
    return label.isEmpty ? raw : label[0].toUpperCase() + label.substring(1);
  }

  // Use the supplied choices. Some controls encode On as zero.
  static bool _binary(DestinationControlVm control) =>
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

  /// One key, or one for each choice of a setting that has a row to itself.
  List<Widget> _control(
    BuildContext context,
    DestinationControlVm control,
    _SetupGroup group,
  ) {
    final alone = group.controls.length + group.actions.length == 1;
    final label = _short(control, group.title);
    final value = control.valueLabel ?? '–';
    if (_shownOnly(control)) {
      return [_Value(alone ? value : '$label: $value')];
    }
    final reason = store.mixerSetupControlIsCurrent(control)
        ? null
        : store.setup.setupUnavailable ?? 'Not ready yet';
    final name = '${group.title}, $label';
    final review = control.surface == 'bus_link'
        ? _actions
              .where((a) => a.id == 'bus_link' && a.unavailable == null)
              .firstOrNull
        : null;
    final binary = _binary(control);
    if (control.value != null && (binary || review != null)) {
      final on = binary ? value == 'On' : control.value == 1;
      return [
        _Key(
          name,
          label: label,
          on: on,
          unavailableReason: reason,
          onTap: (_) => review != null
              ? showSetupAction(
                  context,
                  store.setup,
                  review,
                  values: {'pair': control.id, 'linked': '${!on}'},
                )
              : _ask(
                  context,
                  control,
                  control.choices.firstWhere(
                    (choice) => choice.label == (on ? 'Off' : 'On'),
                  ),
                  title: name,
                  confirm: on ? 'Turn off' : 'Turn on',
                ),
        ),
      ];
    }
    if (alone && control.choices.length > 1 && control.choices.length <= 5) {
      return [
        for (final choice in control.choices)
          _Key(
            '${group.title}, ${choice.label}',
            label: choice.label,
            on: choice.value == control.value,
            choice: true,
            unavailableReason: reason,
            onTap: (_) async {
              if (choice.value == control.value) return;
              await _ask(
                context,
                control,
                choice,
                title: '${group.title} ${choice.label}',
                confirm: 'Change',
              );
            },
          ),
      ];
    }
    final menu = control.surface == 'global' && control.choices.isNotEmpty;
    return [
      _Key(
        name,
        label: label,
        value: value,
        trailing: menu ? Icons.arrow_drop_down : null,
        unavailableReason: reason,
        onTap: (key) => menu
            ? _choose(key, control)
            : showConsoleDialog<void>(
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
    ];
  }

  /// Nobody hears these, and a second tap undoes them.
  static const _silent = {'midi_setup', 'safe_levels'};

  /// These change the whole mixer, so most ask first. The key lights up when
  /// the mixer has the new value.
  Future<void> _ask(
    BuildContext context,
    DestinationControlVm control,
    DestinationChoiceVm choice, {
    required String title,
    required String confirm,
  }) async {
    final epoch = store.controlAccessEpoch;
    if (_silent.contains(control.surface)) {
      return _apply(context, control, choice.value, epoch);
    }
    final confirmed = await showConsoleConfirmation(
      context,
      title: title,
      message: control.surface == 'clock_rate'
          ? 'Mute Main LR before changing the sample rate.'
          : control.description,
      confirmLabel: confirm,
    );
    if (confirmed && context.mounted) {
      await _apply(context, control, choice.value, epoch);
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
