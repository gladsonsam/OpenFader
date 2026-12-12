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
        _DisplayPreferences(prefs: prefs, first: desktop == null),
        _SurfaceSection(store: store, toast: toast),
        _StripLayoutSection(store: store),
        _LayersSection(store: store, toast: toast),
      ],
    );
  }
}

/// Presentation only. No mixer setup, layer switching or access changes.
Future<void> showMixPreferences(BuildContext anchor, PrefsService prefs) =>
    showAnchoredPopover<void>(
      anchor,
      (context) => Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Padding(
            padding: AppDesign.controlPadding,
            child: Row(
              children: [
                const Expanded(
                  child: ConsoleText(
                    'Settings',
                    role: ConsoleTextRole.sectionTitle,
                  ),
                ),
                ConsoleButton(
                  label: 'Done',
                  onPressed: () => Navigator.pop(context),
                ),
              ],
            ),
          ),
          Flexible(
            child: SingleChildScrollView(
              padding: AppDesign.panelPadding,
              child: InlineFeedbackScope(
                builder: (context) => ListenableBuilder(
                  listenable: prefs,
                  builder: (context, _) =>
                      _DisplayPreferences(prefs: prefs, first: true),
                ),
              ),
            ),
          ),
        ],
      ),
      width: AppDesign.dialogMaxWidth,
    );

class _DisplayPreferences extends StatelessWidget {
  const _DisplayPreferences({required this.prefs, required this.first});
  final PrefsService prefs;
  final bool first;

  @override
  Widget build(BuildContext context) => Column(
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
        title: 'Touch controls',
        children: [
          _PrefRow(
            label: 'Larger fader touch targets',
            trailing: _Toggle(
              label: 'Larger fader touch targets',
              value: prefs.largeTargets,
              onChanged: (v) async {
                await prefs.setLargeTargets(v);
              },
            ),
          ),
        ],
      ),
    ],
  );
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
