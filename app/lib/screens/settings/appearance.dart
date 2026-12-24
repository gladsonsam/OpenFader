part of '../settings.dart';

/// How the app looks and answers on this device.
class _LookDetail extends StatelessWidget {
  final SettingsStore store;

  /// Only what does something in a mix of one's own.
  final bool ownMix;
  final _OpenPage onOpen;
  const _LookDetail({
    required this.store,
    required this.ownMix,
    required this.onOpen,
  });

  @override
  Widget build(BuildContext context) {
    final prefs = store.prefs;
    Widget page(SettingsSection section, [String value = '']) =>
        _Row(section.label, value: value, onTap: (_) => onOpen(section));
    return ConsoleSections(
      children: [
        page(
          SettingsSection.theme,
          prefs.appearance == 'light' ? 'Light' : 'Dark',
        ),
        _ChoiceRow(
          'Interface size',
          value: prefs.interfaceSize,
          options: const [
            ('comfortable', 'Comfortable'),
            ('compact', 'Compact'),
            ('large', 'Large'),
            ('larger', 'Larger'),
            ('largest', 'Largest'),
          ],
          onChanged: prefs.setInterfaceSize,
        ),
        _SwitchRow(
          'Keep screen awake',
          value: prefs.keepAwake,
          onChanged: prefs.setKeepAwake,
        ),
        if (ownMix) ...[
          _RefreshRate(prefs),
          _LargeTargets(prefs),
        ] else ...[
          page(SettingsSection.meters),
          page(SettingsSection.faders),
          page(SettingsSection.names),
          page(SettingsSection.startup),
        ],
      ],
    );
  }
}

class _RefreshRate extends StatelessWidget {
  final PrefsService prefs;
  const _RefreshRate(this.prefs);

  @override
  Widget build(BuildContext context) => _ChoiceRow(
    'Refresh rate',
    value: '${prefs.meterRate}',
    options: const [('30', '30 fps'), ('60', '60 fps')],
    onChanged: (v) => prefs.setMeterRate(int.parse(v)),
  );
}

class _LargeTargets extends StatelessWidget {
  final PrefsService prefs;
  const _LargeTargets(this.prefs);

  @override
  Widget build(BuildContext context) => _SwitchRow(
    'Larger fader touch targets',
    value: prefs.largeTargets,
    onChanged: prefs.setLargeTargets,
  );
}

class _MetersDetail extends StatelessWidget {
  final PrefsService prefs;
  const _MetersDetail({required this.prefs});

  @override
  Widget build(BuildContext context) => ConsoleSections(
    children: [
      _RefreshRate(prefs),
      _ChoiceRow(
        'Peak hold',
        value: '${prefs.peakHold}',
        options: const [
          ('1', '1 second'),
          ('3', '3 seconds'),
          ('5', '5 seconds'),
        ],
        onChanged: (v) => prefs.setPeakHold(int.parse(v)),
      ),
      _SwitchRow(
        'Hold clip indicators',
        value: prefs.holdClips,
        onChanged: prefs.setHoldClips,
      ),
    ],
  );
}

/// What a tap, a double tap and a hold on the name of a channel do.
class _NamesDetail extends StatelessWidget {
  final PrefsService prefs;
  const _NamesDetail({required this.prefs});

  @override
  Widget build(BuildContext context) => ConsoleSections(
    children: [
      for (final (label, value, unused, set) in [
        ('Tap', prefs.nameGestures.tap, NameAction.none, prefs.setNameTap),
        (
          'Double tap',
          prefs.nameGestures.doubleTap,
          NameAction.select,
          prefs.setNameDoubleTap,
        ),
        ('Hold', prefs.nameGestures.hold, NameAction.select, prefs.setNameHold),
      ])
        _ChoiceRow(
          label,
          semanticLabel: '$label on a channel name',
          value: value.name,
          options: [
            for (final action in NameAction.values)
              if (action != unused) (action.name, action.label),
          ],
          onChanged: set,
        ),
    ],
  );
}

class _FadersDetail extends StatelessWidget {
  final SettingsStore store;
  const _FadersDetail({required this.store});

  @override
  Widget build(BuildContext context) {
    final prefs = store.prefs;
    final soloScope = store.exclusiveSoloScope;
    return ConsoleSections(
      children: [
        _LargeTargets(prefs),
        _SwitchRow(
          'Select on fader touch',
          value: prefs.selectOnFaderTouch,
          onChanged: prefs.setSelectOnFaderTouch,
        ),
        _SwitchRow(
          'Follow last solo',
          value: prefs.followLastSolo,
          onChanged: prefs.setFollowLastSolo,
        ),
        _SwitchRow(
          'Same channel on devices',
          value: prefs.followSelection,
          onChanged: prefs.setFollowSelection,
        ),
        if (soloScope != null)
          _SwitchRow(
            'Exclusive solo',
            value: prefs.exclusiveSolo(soloScope),
            onChanged: (v) async {
              if (store.exclusiveSoloScope != soloScope) {
                throw StateError('Mixer changed. Reopen this setting.');
              }
              await prefs.setExclusiveSolo(soloScope, v);
            },
          ),
      ],
    );
  }
}

/// What the app does when it starts, and when its window closes.
class _StartupDetail extends StatefulWidget {
  final PrefsService prefs;
  final DesktopIntegration? desktop;
  const _StartupDetail({required this.prefs, this.desktop});

  @override
  State<_StartupDetail> createState() => _StartupDetailState();
}

class _StartupDetailState extends State<_StartupDetail> {
  @override
  Widget build(BuildContext context) {
    final prefs = widget.prefs;
    return ConsoleSections(
      children: [
        _ChoiceRow(
          'Start on',
          value: prefs.startupDest,
          options: const [
            ('connections', 'Connections'),
            ('last', 'Last mixer'),
          ],
          onChanged: prefs.setStartupDest,
        ),
        _SwitchRow(
          'Find mixers automatically',
          value: prefs.autoFind,
          onChanged: prefs.setAutoFind,
        ),
        _SwitchRow(
          'Reconnect to the last mixer',
          value: prefs.reconnectLast,
          onChanged: prefs.setReconnectLast,
        ),
        if (widget.desktop case final desktop?) ...[
          _SwitchRow(
            'Close to tray',
            value: desktop.closeToTray,
            onChanged: (value) async {
              await desktop.setCloseToTray(value);
              if (mounted) setState(() {});
            },
          ),
          if (desktop.startupSupported)
            _SwitchRow(
              'Start at sign-in in the tray',
              value: desktop.startAtSignIn,
              onChanged: (value) async {
                await desktop.setStartAtSignIn(value);
                if (mounted) setState(() {});
              },
            ),
        ],
      ],
    );
  }
}
