part of '../settings.dart';

class _MixerSetupDetail extends StatelessWidget {
  final SettingsStore store;
  const _MixerSetupDetail({required this.store});

  @override
  Widget build(BuildContext context) {
    if (!store.mixerConnected) {
      return const _Note('Connect to a mixer to view its setup.');
    }
    final controls = store.mixerSetupControls;
    if (controls.isEmpty) {
      return const _Note('No setup controls are available for this mixer.');
    }
    // Global controls share a wire surface, but each provider target is a
    // separate configuration group (and has its own write/readback guard).
    final groups = controls
        .map((row) => (row.surface, row.surface == 'global' ? row.target : ''))
        .toSet();
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      for (final (surface, target) in groups) ...[
        _Section(
            first: (surface, target) == groups.first,
            title: switch (surface) {
              'global' => controls
                  .firstWhere((row) => row.surface == surface && row.target == target)
                  .targetLabel,
              'bus_link' || 'bus_link_state' => 'Bus links',
              'link_policy_state' || 'link_policy' => 'Link preferences',
              'usb_interface' => 'Audio / USB',
              'safe_levels' => 'Safe Levels',
              'clock_rate' => 'Clock',
              'midi_setup' => 'MIDI',
              'mute_behavior' => 'Mute behavior',
              _ => 'Automix',
            },
            children: [
              for (final control
                  in controls.where((row) => row.surface == surface &&
                      (surface != 'global' || row.target == target)))
                _PrefRow(
                    label: control.label,
                    trailing: surface == 'bus_link_state' ||
                            surface == 'link_policy_state'
                        ? _ValueText(control.valueLabel ?? 'Unavailable')
                        : ConsoleKey(
                            label: control.valueLabel ?? 'Unavailable',
                            semanticLabel: '${control.label}, ${control.valueLabel ?? 'Unavailable'}',
                            unavailableReason:
                                'Fresh mixer readback and control access are required.',
                            onPressed: store.mixerSetupControlIsCurrent(control)
                                ? () => showConsoleDialog<void>(
                                    context,
                                    builder: (_) => DestinationControlEditor(
                                        changes: store,
                                        accessEpoch: () =>
                                            store.controlAccessEpoch,
                                        isCurrent:
                                            store.mixerSetupControlIsCurrent,
                                        apply: store.setMixerSetupControl,
                                        control: control))
                                : null)),
            ]),
        if (surface == 'clock_rate')
          const _Note(
              'Selects the mixer sample rate. Mute Main LR before changing it.'),
        if (surface == 'safe_levels')
          const _Note('Mutes outputs when the mixer powers on.'),
        if (surface == 'usb_interface')
          const _Note(
              'Changes the connected computer’s USB audio channel count.'),
      ],
    ]);
  }
}
