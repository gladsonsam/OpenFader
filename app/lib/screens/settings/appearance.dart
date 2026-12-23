part of '../settings.dart';

class _AppearanceDetail extends StatelessWidget {
  final SettingsStore store;
  final void Function(String) toast;
  final DesktopIntegration? desktop;
  const _AppearanceDetail({
    required this.store,
    required this.toast,
    this.desktop,
  });

  @override
  Widget build(BuildContext context) {
    final prefs = store.prefs;
    return _DisplayPreferences(store: store, prefs: prefs, desktop: desktop);
  }
}

class _DisplayPreferences extends StatelessWidget {
  const _DisplayPreferences({
    required this.store,
    required this.prefs,
    this.desktop,
    this.ownMix = false,
  });
  final DesktopIntegration? desktop;

  /// Only what does something in a mix of one's own.
  final bool ownMix;
  final SettingsStore store;
  final PrefsService prefs;

  @override
  Widget build(BuildContext context) {
    final soloScope = store.exclusiveSoloScope;
    return _Sections(
      children: [
        if (desktop case final desktop?) _DesktopBehavior(desktop: desktop),
        _Section(
          title: 'Display',
          children: [
            _LookRow(prefs),
            _PrefRow(
              label: 'High contrast',
              trailing: _Toggle(
                label: 'High contrast',
                value: prefs.highContrast,
                onChanged: prefs.setHighContrast,
              ),
            ),
            _AccentRow(prefs),
            _PrefRow(
              label: 'Interface size',
              trailing: _Select(
                label: 'Interface size',
                value: prefs.interfaceSize,
                options: const [
                  ('comfortable', 'Comfortable'),
                  ('compact', 'Compact'),
                  ('large', 'Large'),
                  ('larger', 'Larger'),
                  ('largest', 'Largest'),
                ],
                onChanged: (v) async {
                  await prefs.setInterfaceSize(v);
                },
              ),
            ),
            _PrefRow(
              label: 'Keep screen awake',
              trailing: _Toggle(
                label: 'Keep screen awake',
                value: prefs.keepAwake,
                onChanged: (v) async {
                  await prefs.setKeepAwake(v);
                },
              ),
            ),
          ],
        ),
        _Section(
          title: 'Meters',
          children: [
            _PrefRow(
              label: 'Refresh rate',
              desc: 'Lower saves battery',
              trailing: _Select(
                label: 'Refresh rate',
                value: '${prefs.meterRate}',
                options: const [('30', '30 fps'), ('60', '60 fps')],
                onChanged: (v) async {
                  await prefs.setMeterRate(int.parse(v));
                },
              ),
            ),
            if (!ownMix) ...[
              _PrefRow(
                label: 'Peak hold',
                desc: 'How long peaks stay',
                trailing: _Select(
                  label: 'Peak hold',
                  value: '${prefs.peakHold}',
                  options: const [
                    ('1', '1 second'),
                    ('3', '3 seconds'),
                    ('5', '5 seconds'),
                  ],
                  onChanged: (v) async {
                    await prefs.setPeakHold(int.parse(v));
                  },
                ),
              ),
              _PrefRow(
                label: 'Hold clip indicators',
                desc: 'Stay lit as long as the peak',
                trailing: _Toggle(
                  label: 'Hold clip indicators',
                  value: prefs.holdClips,
                  onChanged: (v) async {
                    await prefs.setHoldClips(v);
                  },
                ),
              ),
            ],
          ],
        ),
        if (!ownMix)
          _Section(
            title: 'Touching a channel name',
            children: [
              for (final (label, value, unused, set) in [
                (
                  'Tap',
                  prefs.nameGestures.tap,
                  NameAction.none,
                  prefs.setNameTap,
                ),
                (
                  'Double tap',
                  prefs.nameGestures.doubleTap,
                  NameAction.select,
                  prefs.setNameDoubleTap,
                ),
                (
                  'Hold',
                  prefs.nameGestures.hold,
                  NameAction.select,
                  prefs.setNameHold,
                ),
              ])
                _PrefRow(
                  label: label,
                  trailing: _Select(
                    label: '$label on a channel name',
                    value: value.name,
                    options: [
                      for (final action in NameAction.values)
                        if (action != unused) (action.name, action.label),
                    ],
                    onChanged: set,
                  ),
                ),
            ],
          ),
        _Section(
          title: 'Interaction',
          children: [
            _PrefRow(
              label: 'Larger fader touch targets',
              desc: 'Also larger keys on the mixer',
              trailing: _Toggle(
                label: 'Larger fader touch targets',
                value: prefs.largeTargets,
                onChanged: (v) async {
                  await prefs.setLargeTargets(v);
                },
              ),
            ),
            if (!ownMix) ...[
              _PrefRow(
                label: 'Select on fader touch',
                desc: 'Selects the channel you move',
                trailing: _Toggle(
                  label: 'Select on fader touch',
                  value: prefs.selectOnFaderTouch,
                  onChanged: prefs.setSelectOnFaderTouch,
                ),
              ),
              _PrefRow(
                label: 'Follow last solo',
                desc: 'Selects the channel you solo',
                trailing: _Toggle(
                  label: 'Follow last solo',
                  value: prefs.followLastSolo,
                  onChanged: prefs.setFollowLastSolo,
                ),
              ),
              _PrefRow(
                label: 'Same channel on devices',
                desc: 'Where this is also on',
                trailing: _Toggle(
                  label: 'Same channel on devices',
                  value: prefs.followSelection,
                  onChanged: prefs.setFollowSelection,
                ),
              ),
            ],
            if (soloScope != null && !ownMix)
              _PrefRow(
                label: 'Exclusive solo',
                desc: 'Unlinked inputs and returns',
                trailing: _Toggle(
                  label: 'Exclusive solo',
                  value: prefs.exclusiveSolo(soloScope),
                  onChanged: (v) async {
                    if (store.exclusiveSoloScope != soloScope) {
                      throw StateError('Mixer changed. Reopen this setting.');
                    }
                    await prefs.setExclusiveSolo(soloScope, v);
                  },
                ),
              ),
          ],
        ),
      ],
    );
  }
}

class _DesktopBehavior extends StatefulWidget {
  const _DesktopBehavior({required this.desktop});
  final DesktopIntegration desktop;
  @override
  State<_DesktopBehavior> createState() => _DesktopBehaviorState();
}

class _DesktopBehaviorState extends State<_DesktopBehavior> {
  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      _Section(
        title: 'Desktop behavior',
        children: [
          _PrefRow(
            label: 'Close to tray',
            desc: 'Keeps running when closed',
            trailing: _Toggle(
              label: 'Close to tray',
              value: widget.desktop.closeToTray,
              onChanged: (value) async {
                await widget.desktop.setCloseToTray(value);
                if (mounted) setState(() {});
              },
            ),
          ),
          if (widget.desktop.startupSupported)
            _PrefRow(
              label: 'Start at sign-in in the tray',
              trailing: _Toggle(
                label: 'Start at sign-in in the tray',
                value: widget.desktop.startAtSignIn,
                onChanged: (value) async {
                  await widget.desktop.setStartAtSignIn(value);
                  if (mounted) setState(() {});
                },
              ),
            ),
        ],
      ),
    ],
  );
}
