part of '../settings.dart';

/// How the app looks and answers on this device.
class _LookDetail extends StatefulWidget {
  final SettingsStore store;
  final DesktopIntegration? desktop;

  /// Only what does something in a mix of one's own.
  final bool ownMix;
  const _LookDetail({
    required this.store,
    required this.desktop,
    required this.ownMix,
  });

  @override
  State<_LookDetail> createState() => _LookDetailState();
}

class _LookDetailState extends State<_LookDetail> {
  /// The computer keeps these, not the preferences.
  Future<void> _ofDesktop(Future<void> change) async {
    await change;
    if (mounted) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final store = widget.store;
    final prefs = store.prefs;
    final own = widget.ownMix;
    final soloScope = own ? null : store.exclusiveSoloScope;
    return _Form([
      ConsoleFormRow('Appearance', [
        ..._choices('Appearance', prefs.appearance, const [
          ('dark', 'Dark'),
          ('light', 'Light'),
        ], prefs.setAppearance),
        _toggle(
          'High contrast',
          'High contrast',
          prefs.highContrast,
          prefs.setHighContrast,
        ),
      ]),
      ConsoleFormRow('Accent color', _accents(context, prefs)),
      ConsoleFormRow(
        'Interface size',
        _choices('Interface size', prefs.interfaceSize, const [
          ('compact', 'Compact'),
          ('comfortable', 'Comfortable'),
          ('large', 'Large'),
          ('larger', 'Larger'),
          ('largest', 'Largest'),
        ], prefs.setInterfaceSize),
      ),
      ConsoleFormRow('Screen', [
        _toggle(
          'Keep screen awake',
          'Keep awake',
          prefs.keepAwake,
          prefs.setKeepAwake,
        ),
        if (!own)
          _toggle(
            'Hold clip indicators',
            'Hold clip lights',
            prefs.holdClips,
            prefs.setHoldClips,
          ),
      ]),
      ConsoleFormRow(
        'Refresh rate',
        _choices('Refresh rate', prefs.meterRate, const [
          (30, '30 fps'),
          (60, '60 fps'),
        ], prefs.setMeterRate),
      ),
      if (!own)
        ConsoleFormRow(
          'Peak hold',
          _choices('Peak hold', prefs.peakHold, const [
            (1, '1 second'),
            (3, '3 seconds'),
            (5, '5 seconds'),
          ], prefs.setPeakHold),
        ),
      ConsoleFormRow('Faders', [
        _toggle(
          'Larger fader touch targets',
          'Large targets',
          prefs.largeTargets,
          prefs.setLargeTargets,
        ),
        if (!own)
          _toggle(
            'Select on fader touch',
            'Select on touch',
            prefs.selectOnFaderTouch,
            prefs.setSelectOnFaderTouch,
          ),
      ]),
      if (!own) ...[
        ConsoleFormRow('Selected channel', [
          _toggle(
            'Follow last solo',
            'Follow solo',
            prefs.followLastSolo,
            prefs.setFollowLastSolo,
          ),
          _toggle(
            'Same channel on devices',
            'Same on devices',
            prefs.followSelection,
            prefs.setFollowSelection,
          ),
        ]),
        if (soloScope != null)
          ConsoleFormRow('Solo', [
            _toggle(
              'Exclusive solo',
              'One at a time',
              prefs.exclusiveSolo(soloScope),
              (on) async {
                if (store.exclusiveSoloScope != soloScope) {
                  throw StateError('Mixer changed. Reopen this setting.');
                }
                await prefs.setExclusiveSolo(soloScope, on);
              },
            ),
          ]),
        ConsoleFormRow('Channel names', _names(prefs)),
        ConsoleFormRow(
          'Start on',
          _choices('Start on', prefs.startupDest, const [
            ('connections', 'Connections'),
            ('last', 'Last mixer'),
          ], prefs.setStartupDest),
        ),
        ConsoleFormRow('When it starts', [
          _toggle(
            'Find mixers automatically',
            'Find mixers',
            prefs.autoFind,
            prefs.setAutoFind,
          ),
          _toggle(
            'Reconnect to the last mixer',
            'Reconnect',
            prefs.reconnectLast,
            prefs.setReconnectLast,
          ),
        ]),
        if (widget.desktop case final desktop?)
          ConsoleFormRow('Tray', [
            _toggle(
              'Close to tray',
              'Close to tray',
              desktop.closeToTray,
              (on) => _ofDesktop(desktop.setCloseToTray(on)),
            ),
            if (desktop.startupSupported)
              _toggle(
                'Start at sign-in in the tray',
                'Start at sign-in',
                desktop.startAtSignIn,
                (on) => _ofDesktop(desktop.setStartAtSignIn(on)),
              ),
          ]),
      ],
    ]);
  }

  /// What a tap, a double tap and a hold on the name of a channel do.
  List<Widget> _names(PrefsService prefs) => [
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
      _Key(
        '$label on a channel name',
        label: label,
        value: value.label,
        trailing: Icons.arrow_drop_down,
        onTap: (key) async {
          final chosen = await showAnchoredMenu<NameAction>(key, [
            for (final action in NameAction.values)
              if (action != unused)
                CheckedPopupMenuItem(
                  value: action,
                  checked: action == value,
                  height: AppDesign.controlHeight,
                  child: Text(action.label),
                ),
          ]);
          if (chosen != null && chosen != value) await set(chosen.name);
        },
      ),
  ];
}
