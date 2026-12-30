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
    // Of the device itself, without the size chosen here.
    final text =
        MediaQueryData.fromView(View.of(context)).textScaler.scale(16) / 16;
    final sizes = PrefsService.interfaceSizesOn(text);
    return ConsoleForm(
      sections: [
        ConsoleFormSection('Look', [
          _choice('Appearance', prefs.appearance, const [
            ('dark', 'Dark'),
            ('light', 'Light'),
          ], prefs.setAppearance),
          _switch('High contrast', prefs.highContrast, prefs.setHighContrast),
          _accent(context, prefs),
          if (sizes.length > 1)
            _choice('Interface size', prefs.interfaceSizeOn(text), [
              for (final (size, name) in const [
                ('compact', 'Compact'),
                ('comfortable', 'Comfortable'),
                ('large', 'Large'),
                ('larger', 'Larger'),
                ('largest', 'Largest'),
              ])
                if (sizes.contains(size)) (size, name),
            ], prefs.setInterfaceSize),
          _switch('Keep screen awake', prefs.keepAwake, prefs.setKeepAwake),
        ]),
        ConsoleFormSection('Meters', [
          _choice('Refresh rate', prefs.meterRate, const [
            (30, '30 fps'),
            (60, '60 fps'),
          ], prefs.setMeterRate),
          if (!own) ...[
            _choice('Peak hold', prefs.peakHold, const [
              (1, '1 second'),
              (3, '3 seconds'),
              (5, '5 seconds'),
            ], prefs.setPeakHold),
            _switch(
              'Hold clip indicators',
              prefs.holdClips,
              prefs.setHoldClips,
            ),
            if (store.liveHelpOffered)
              _switch('Live help', prefs.liveHelp, prefs.setLiveHelp),
          ],
        ]),
        ConsoleFormSection('Faders and selecting', [
          _switch(
            'Larger fader touch targets',
            prefs.largeTargets,
            prefs.setLargeTargets,
          ),
          if (!own) ...[
            _switch(
              'Select on fader touch',
              prefs.selectOnFaderTouch,
              prefs.setSelectOnFaderTouch,
            ),
            _switch(
              'Follow last solo',
              prefs.followLastSolo,
              prefs.setFollowLastSolo,
            ),
            _switch(
              'Same channel on devices',
              prefs.followSelection,
              prefs.setFollowSelection,
            ),
          ],
          if (soloScope != null)
            _switch('Exclusive solo', prefs.exclusiveSolo(soloScope), (
              on,
            ) async {
              if (store.exclusiveSoloScope != soloScope) {
                throw StateError('Mixer changed. Reopen this setting.');
              }
              await prefs.setExclusiveSolo(soloScope, on);
            }),
        ]),
        if (!own) ...[
          ConsoleFormSection('Touching a channel name', _names(prefs)),
          // A browser always opens the page of its computer.
          if (!kIsWeb)
            ConsoleFormSection('Startup', [
              _choice('Start on', prefs.startupDest, const [
                ('connections', 'Connections'),
                ('last', 'Last mixer'),
              ], prefs.setStartupDest),
              _switch(
                'Find mixers automatically',
                prefs.autoFind,
                prefs.setAutoFind,
              ),
              _switch(
                'Reconnect to the last mixer',
                prefs.reconnectLast,
                prefs.setReconnectLast,
              ),
              if (widget.desktop case final desktop?) ...[
                _switch(
                  'Close to tray',
                  desktop.closeToTray,
                  (on) => _ofDesktop(desktop.setCloseToTray(on)),
                ),
                if (desktop.startupSupported)
                  _switch(
                    'Start in tray at sign-in',
                    desktop.startAtSignIn,
                    (on) => _ofDesktop(desktop.setStartAtSignIn(on)),
                  ),
              ],
            ]),
        ],
      ],
    );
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
      _choice(
        label,
        value,
        [
          for (final action in NameAction.values)
            if (action != unused) (action, action.label),
        ],
        (action) => set(action.name),
        semanticLabel: '$label on a channel name',
      ),
  ];
}
