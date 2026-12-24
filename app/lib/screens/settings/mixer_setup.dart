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

/// Settings and reviewed changes with one title.
class _SetupGroup {
  final String title;
  final controls = <DestinationControlVm>[];
  final actions = <SetupAction>[];
  _SetupGroup(this.title);

  /// It is one row, so it needs no page of its own.
  bool get alone =>
      controls.length + actions.length == 1 &&
      (actions.isNotEmpty ||
          !hasNote &&
              _MixerSetupDetail._name(controls.first, title).toLowerCase() ==
                  title.toLowerCase());

  bool get hasNote => controls.any((c) => c.surface == 'clock_rate');
}

/// What the mixer can set, or what the one that is away could.
Map<String, _SetupGroup> _setupGroups(SettingsStore store) {
  final kept = store.keptMixerSetup;
  final groups = <String, _SetupGroup>{};
  if (!store.mixerConnected && kept == null) return groups;
  _SetupGroup of(String title) => groups[title] ??= _SetupGroup(title);
  for (final control in kept?.controls ?? store.mixerSetupControls) {
    if (_MixerSetupDetail._shownOnly(control) && control.valueLabel == null) {
      continue;
    }
    of(_mixerSetupGroup(control)).controls.add(control);
  }
  for (final action in kept?.actions ?? store.setup.setupActions) {
    // Bus links keep their rows, which open the review.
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
  final _OpenPage onOpen;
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
    Widget ofMixer(Widget child) => Opacity(
      opacity: kept == null ? 1 : AppDesign.lastKnownOpacity,
      child: child,
    );
    return _Column([
      ConsoleSections(
        children: [
          if (known)
            ofMixer(
              MixerIdentityRow(
                store: store.mixerName,
                kept: kept == null
                    ? null
                    : (
                        name: kept.name,
                        model: kept.model,
                        renames: kept.renames,
                      ),
              ),
            ),
          _Row(
            'Access limits',
            value: limits.accessLocked
                ? 'Locked'
                : blocked == 0
                ? 'Off'
                : '$blocked on',
            onTap: (_) => onOpen(SettingsSection.access),
          ),
          for (final link in links)
            if (link.row == SettingsLinkPlace.mixer)
              _Row(link.label, onTap: (_) => link.onOpen()),
        ],
      ),
      if (groups.isNotEmpty || lan)
        ofMixer(
          ConsoleSections(
            children: [
              for (final group in groups)
                if (group.alone)
                  _MixerSetupDetail(
                    store: store,
                    group: group.title,
                  ).row(context, group)
                else
                  _Row(
                    group.title,
                    onTap: (_) => onOpen(SettingsSection.setup, group.title),
                  ),
              if (lan)
                _Row(
                  'Stored LAN settings',
                  unavailableReason: store.storedLan.lanUnavailable,
                  onTap: (_) => showStoredLan(context, store.storedLan),
                ),
            ],
          ),
        ),
    ]);
  }
}

/// One group of settings of the mixer.
class _MixerSetupDetail extends StatelessWidget {
  final SettingsStore store;
  final String group;
  const _MixerSetupDetail({required this.store, required this.group});

  @override
  Widget build(BuildContext context) {
    final group = _setupGroups(store)[this.group];
    if (group == null) return const _Line('This mixer does not have it');
    return Opacity(
      opacity: store.keptMixerSetup == null ? 1 : AppDesign.lastKnownOpacity,
      child: _Column([
        if (group.hasNote)
          const _Line('Mute Main LR before changing the sample rate.'),
        ConsoleSections(
          children: [
            for (final control in group.controls)
              _control(context, control, _name(control, group.title)),
            for (final action in group.actions) _action(context, action),
          ],
        ),
      ]),
    );
  }

  /// The only row of [group].
  Widget row(BuildContext context, _SetupGroup group) => group.actions.isEmpty
      ? _control(context, group.controls.first, group.title)
      : _action(context, group.actions.first);

  Widget _action(BuildContext context, SetupAction action) => _Row(
    action.label,
    unavailableReason: store.setup.setupUnavailable,
    onTap: (_) => showSetupAction(context, store.setup, action),
  );

  List<SetupAction> get _actions =>
      store.keptMixerSetup?.actions ?? store.setup.setupActions;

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

  Widget _control(
    BuildContext context,
    DestinationControlVm control,
    String label,
  ) {
    final value = control.valueLabel ?? '–';
    if (_shownOnly(control)) return _Readout(label, value);
    final enabled = store.mixerSetupControlIsCurrent(control);
    final reason = enabled
        ? null
        : store.setup.setupUnavailable ?? 'Not ready yet.';
    final name = '$group, $label';
    final binary = _binary(control);
    final review = control.surface == 'bus_link'
        ? _actions
              .where((a) => a.id == 'bus_link' && a.unavailable == null)
              .firstOrNull
        : null;
    if (control.value != null && (binary || review != null)) {
      return _SwitchRow(
        label,
        semanticLabel: name,
        value: binary ? value == 'On' : control.value == 1,
        unavailableReason: reason,
        onChanged: (on) => review != null
            ? showSetupAction(
                context,
                store.setup,
                review,
                values: {'pair': control.id, 'linked': '${control.value != 1}'},
              )
            : _switch(context, control, name, on),
      );
    }
    final menu =
        control.surface == 'global' && !binary && control.choices.isNotEmpty;
    return _Row(
      label,
      semanticLabel: name,
      value: value,
      unavailableReason: reason,
      onTap: (row) => menu
          ? _choose(row, control)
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
