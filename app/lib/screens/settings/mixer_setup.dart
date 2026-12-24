part of '../settings.dart';

/// The heading over a setting of the mixer.
String _mixerSetupGroup(DestinationControlVm head) => switch (head.surface) {
  'global' => head.destinationName,
  'output_link' || 'bus_link' || 'bus_link_state' => 'Bus links',
  'link_policy_state' || 'link_policy' => 'Linked channels share',
  'usb_interface' || 'autosave' || 'clock_rate' => _mixerGroup,
  'midi_setup' => 'MIDI',
  'mute_behavior' || 'safe_levels' => 'Mutes',
  _ => 'Automix',
};

const _mixerGroup = 'Mixer', _networkGroup = 'Network';

String _setupActionGroup(SetupAction action) =>
    action.id.startsWith('wifi') ? _networkGroup : action.group;

/// Settings and reviewed changes with one heading.
class _SetupGroup {
  final controls = <DestinationControlVm>[];
  final actions = <SetupAction>[];
}

/// What the mixer can set, or what the one that is away could.
Map<String, _SetupGroup> _setupGroups(SettingsStore store) {
  final kept = store.keptMixerSetup;
  final groups = <String, _SetupGroup>{};
  if (!store.mixerConnected && kept == null) return groups;
  _SetupGroup of(String title) => groups[title] ??= _SetupGroup();
  for (final control in kept?.controls ?? store.mixerSetupControls) {
    if (_MixerDetail._shownOnly(control) && control.valueLabel == null) {
      continue;
    }
    of(_mixerSetupGroup(control)).controls.add(control);
  }
  for (final action in kept?.actions ?? store.setup.setupActions) {
    // Bus links keep their lines, which open the review.
    if (action.id != 'bus_link' && action.unavailable == null) {
      of(_setupActionGroup(action)).actions.add(action);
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
    final groups = known ? _setupGroups(store) : const <String, _SetupGroup>{};
    final lan = known && (kept?.lan ?? store.storedLan.lanOffered);
    // As it was left, until the mixer is back.
    Widget ofMixer(Widget line) => kept == null
        ? line
        : Opacity(opacity: AppDesign.lastKnownOpacity, child: line);
    List<Widget> lines(String title) => [
      for (final control
          in groups[title]?.controls ?? const <DestinationControlVm>[])
        ofMixer(_control(context, control, title)),
      for (final action in groups[title]?.actions ?? const <SetupAction>[])
        ofMixer(
          _Line(
            action.label,
            icon: Icons.chevron_right,
            danger: action.id == 'reset',
            unavailableReason: store.setup.setupUnavailable,
            onTap: (_) => showSetupAction(context, store.setup, action),
          ),
        ),
    ];
    return ConsoleForm(
      sections: [
        ConsoleFormSection(_mixerGroup, [
          if (known) ofMixer(_name(context, kept)),
          _Line(
            'Access limits',
            value: limits.accessLocked
                ? 'Locked'
                : blocked == 0
                ? 'Off'
                : '$blocked on',
            icon: Icons.chevron_right,
            onTap: (_) => onOpen(SettingsSection.access),
          ),
          for (final link in links)
            if (link.row == SettingsLinkPlace.mixer)
              _Line(
                link.label,
                icon: Icons.chevron_right,
                onTap: (_) => link.onOpen(),
              ),
          ...lines(_mixerGroup),
        ]),
        for (final title in groups.keys)
          if (title != _mixerGroup && title != _networkGroup)
            ConsoleFormSection(title, lines(title)),
        ConsoleFormSection(_networkGroup, [
          ...lines(_networkGroup),
          if (lan)
            ofMixer(
              _Line(
                'Stored LAN settings',
                icon: Icons.chevron_right,
                unavailableReason: store.storedLan.lanUnavailable,
                onTap: (_) => showStoredLan(context, store.storedLan),
              ),
            ),
        ]),
      ],
    );
  }

  Widget _name(BuildContext context, KeptMixerSetup? kept) {
    final names = store.mixerName;
    final now = store.openMixerName;
    final read = kept == null
        ? now
        : kept.name.isEmpty
        ? kept.model
        : kept.name;
    final offered = kept?.renames ?? names.mixerNameOffered;
    return _Line(
      'Name',
      semanticLabel: offered ? 'Rename mixer' : null,
      value: read,
      icon: offered ? Icons.edit_outlined : null,
      unavailableReason: !offered
          ? null
          : kept != null
          ? 'Not connected'
          : names.mixerNameUnavailable,
      onTap: offered ? (_) => showMixerName(context, names) : null,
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
    final name = switch (control.surface) {
      'usb_interface' => 'USB interface',
      'clock_rate' => 'Sample rate',
      'safe_levels' => 'Mute outputs at power-on',
      'output_link' => control.targetLabel,
      _ => null,
    };
    if (name != null) return name;
    final raw = control.label;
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

  Widget _control(
    BuildContext context,
    DestinationControlVm control,
    String title,
  ) {
    final label = _short(control, title);
    final value = control.valueLabel ?? '–';
    if (_shownOnly(control)) return _Line(label, value: value, onTap: null);
    final reason = store.mixerSetupControlIsCurrent(control)
        ? null
        : store.setup.setupUnavailable ?? 'Not ready yet';
    final name = '$title, $label';
    final review = control.surface == 'bus_link'
        ? _actions
              .where((a) => a.id == 'bus_link' && a.unavailable == null)
              .firstOrNull
        : null;
    final binary = _binary(control);
    if (control.value != null && (binary || review != null)) {
      final on = binary ? value == 'On' : control.value == 1;
      return _Line(
        label,
        semanticLabel: name,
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
      );
    }
    final menu = control.choices.isNotEmpty;
    return _Line(
      label,
      semanticLabel: name,
      value: value,
      icon: menu ? Icons.arrow_drop_down : Icons.edit_outlined,
      unavailableReason: reason,
      onTap: (line) => menu
          ? _choose(line, control, label)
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
    );
  }

  /// Nobody hears these, and a second tap undoes them.
  static const _silent = {'midi_setup', 'safe_levels'};

  /// These change the whole mixer, so most ask first. The switch moves when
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
    String label,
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
    if (choice == null || choice == control.value || !anchor.mounted) return;
    if (control.surface == 'global') {
      return _apply(anchor, control, choice, epoch);
    }
    final option = control.choices.firstWhere((o) => o.value == choice);
    await _ask(
      anchor,
      control,
      option,
      title: '$label ${option.label}',
      confirm: 'Change',
    );
  }
}
