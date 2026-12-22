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
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (desktop != null) _DesktopBehavior(desktop: desktop!),
        _DisplayPreferences(store: store, prefs: prefs, first: desktop == null),
      ],
    );
  }
}

class _DisplayPreferences extends StatelessWidget {
  const _DisplayPreferences({
    required this.store,
    required this.prefs,
    required this.first,
  });
  final SettingsStore store;
  final PrefsService prefs;
  final bool first;

  @override
  Widget build(BuildContext context) {
    final soloScope = store.exclusiveSoloScope;
    return Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      _Section(
        first: first,
        title: 'Display',
        children: [
          _PrefRow(
            label: 'Appearance',
            trailing: _Select(
              label: 'Appearance',
              value: prefs.appearance,
              options: const [
                ('dark', 'Dark'),
                ('light', 'Light'),
                ('system', 'System'),
              ],
              onChanged: (v) async {
                await prefs.setAppearance(v);
              },
            ),
          ),
          _PrefRow(
            label: 'Accent color',
            trailing: _Select(
              label: 'Accent color',
              value: prefs.accent,
              options: const [
                ('lime', 'Lime'),
                ('ocean', 'Ocean'),
                ('violet', 'Violet'),
                ('amber', 'Amber'),
              ],
              onChanged: (v) async {
                await prefs.setAccent(v);
              },
            ),
          ),
          _PrefRow(
            label: 'Interface size',
            desc: 'Space around buttons and in lists',
            trailing: _Select(
              label: 'Interface size',
              value: prefs.interfaceSize,
              options: const [
                ('comfortable', 'Comfortable'),
                ('compact', 'Compact'),
                ('large', 'Large'),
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
            desc: 'A lower rate uses less battery',
            trailing: _Select(
              label: 'Refresh rate',
              value: '${prefs.meterRate}',
              options: const [('30', '30 fps'), ('60', '60 fps')],
              onChanged: (v) async {
                await prefs.setMeterRate(int.parse(v));
              },
            ),
          ),
          _PrefRow(
            label: 'Peak hold',
            desc: 'How long the highest level stays',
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
      ),
      _Section(
        title: 'Touching a channel name',
        children: [
          for (final (label, value, unused, set) in [
            ('Tap', prefs.nameGestures.tap, NameAction.none, prefs.setNameTap),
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
          _PrefRow(
            label: 'Select on fader touch',
            desc: 'Touching a fader selects its channel',
            trailing: _Toggle(
              label: 'Select on fader touch',
              value: prefs.selectOnFaderTouch,
              onChanged: prefs.setSelectOnFaderTouch,
            ),
          ),
          _PrefRow(
            label: 'Follow last solo',
            desc: 'A new solo selects its channel',
            trailing: _Toggle(
              label: 'Follow last solo',
              value: prefs.followLastSolo,
              onChanged: prefs.setFollowLastSolo,
            ),
          ),
          if (soloScope != null)
            _PrefRow(
              label: 'Exclusive solo',
              desc: 'Unlinked inputs and returns on this mixer',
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
        first: true,
        title: 'Desktop behavior',
        children: [
          _PrefRow(
            label: 'Close to tray',
            desc: 'Closing the window keeps the app running',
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
