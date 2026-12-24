part of '../settings.dart';

const _repo = 'https://github.com/gladsonsam/OpenFader';

/// Only computers can run plugins.
bool get _hasPlugins =>
    !kIsWeb &&
    (defaultTargetPlatform == TargetPlatform.linux ||
        defaultTargetPlatform == TargetPlatform.macOS ||
        defaultTargetPlatform == TargetPlatform.windows);

Future<void> _openSite(String url) async {
  final uri = Uri.parse(url);
  if (!await launchUrl(uri, mode: LaunchMode.externalApplication)) {
    throw 'Could not open $url';
  }
}

class _HelpDetail extends StatelessWidget {
  final SettingsStore store;
  final List<SettingsLink> links;
  final void Function(String) toast;
  final ValueChanged<SettingsSection> onOpen;
  const _HelpDetail({
    required this.store,
    required this.links,
    required this.toast,
    required this.onOpen,
  });

  @override
  Widget build(BuildContext context) {
    Widget page(SettingsSection section) => _Line(
      section.label,
      icon: Icons.chevron_right,
      onTap: (_) => onOpen(section),
    );
    Widget site(String name, String url) =>
        _Line(name, icon: Icons.open_in_new, onTap: (_) => _openSite(url));
    return _Column([
      ConsoleForm(
        sections: [
          ConsoleFormSection('Guides', [
            page(SettingsSection.connectionHelp),
            if (_KeyboardKeys.useful) page(SettingsSection.keyboard),
          ]),
          ConsoleFormSection('Support', [
            site('Report a bug', '$_repo/issues/new?labels=bug'),
            site('Request a feature', '$_repo/issues/new?labels=enhancement'),

            for (final link in links)
              if (link.row == SettingsLinkPlace.help)
                _Line(
                  link.label,
                  icon: Icons.chevron_right,
                  onTap: (_) => link.onOpen(),
                ),
            if (store.mixes.unavailableReason == null)
              _Line(
                'Export diagnostics',
                onTap: (_) async {
                  await store.exportDiagnostics();
                  toast('Diagnostics exported');
                },
              ),
          ]),
          ConsoleFormSection('About OpenFader', [
            site('Source code', _repo),
            site('Contributors', '$_repo/graphs/contributors'),
            _Line(
              'Licences & credits',
              onTap: (_) => showConsoleDialog<void>(
                context,
                builder: (context) => ConsoleToolPanel(
                  title: 'Licences & credits',
                  children: [
                    Flexible(
                      child: SingleChildScrollView(
                        child: ConsoleText(
                          'OpenFader is free and open source. The project repository contains the current licence and contributor information.\n\n'
                          'Interface typeface: Barlow. Toolbar symbols and the OpenFader logo are vector artwork.'
                          '${_hasPlugins ? '\n\nVST is a registered trademark of Steinberg Media Technologies GmbH.' : ''}',
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ]),
        ],
      ),
      Padding(
        padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
        child: Row(
          spacing: AppDesign.spaceMd,
          children: [
            BrandLogo(
              size: AppDesign.controlHeight,
              semanticsLabel: 'OpenFader logo',
            ),
            const Expanded(
              child: ConsoleText(
                'Made by Gladson Sam',
                tone: ConsoleTextTone.muted,
              ),
            ),
          ],
        ),
      ),
    ]);
  }
}

class _ConnectionHelp extends StatelessWidget {
  const _ConnectionHelp();

  @override
  Widget build(BuildContext context) => _Column([
    for (final (title, lines) in const [
      (
        'My mixer does not appear',
        [
          'Connect this device and the mixer to the same network. Then tap '
              'Discover on Connections.',
          'If it is not found, tap Add manually and enter its address. The '
              'mixer shows it in its network settings.',
          'To join a computer that runs OpenFader, choose Add device there '
              'and scan the code.',
        ],
      ),
      (
        'A mixer will not reconnect',
        [
          'Check that the mixer is on and that its address has not changed. '
              'Then connect again on Connections.',
        ],
      ),
    ])
      ConsoleGroup(
        title: title,
        children: [
          for (final line in lines)
            ConsoleText(line, tone: ConsoleTextTone.muted),
        ],
      ),
  ]);
}

/// The same lines as in the guide on the website.
class _KeyboardKeys extends StatelessWidget {
  const _KeyboardKeys();

  /// On a computer, in a browser too.
  static bool get useful => switch (defaultTargetPlatform) {
    TargetPlatform.linux ||
    TargetPlatform.macOS ||
    TargetPlatform.windows => true,
    _ => false,
  };

  @override
  Widget build(BuildContext context) {
    final undo = defaultTargetPlatform == TargetPlatform.macOS
        ? 'Cmd+Z'
        : 'Ctrl+Z';
    List<Widget> lines(List<(String, String)> keys) => [
      for (final (key, does) in keys)
        Padding(
          padding: const EdgeInsets.symmetric(
            horizontal: AppDesign.spaceLg,
            vertical: AppDesign.spaceMd,
          ),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            spacing: AppDesign.spaceMd,
            children: [
              Expanded(flex: 2, child: ConsoleText(key)),
              Expanded(
                flex: 3,
                child: ConsoleText(does, tone: ConsoleTextTone.muted),
              ),
            ],
          ),
        ),
    ];
    return ConsoleSections(
      children: [
        ...lines([
          ('Up / Down', 'Nudge the fader. Hold Shift for fine steps'),
          ('Left / Right', 'Select the next or previous channel'),
          ('M', 'Mute'),
          ('S', 'Solo'),
          (undo, 'Undo'),
          (
            'F6 / Shift+F6',
            'Go to the next or previous area: strips, main strip, sidebar, '
                'top bar',
          ),
          (
            'Page Down / Page Up',
            'Go to the same control of the next or previous channel',
          ),
          ('Tab', 'Go to the next control. A line shows where you are'),
          ('Enter or Space', 'Press it'),
          ('Arrows', 'Change its value, or go to another control'),
          ('Shift+F10', 'Same as holding it'),
          ('Right-click', 'What you can do with the channel'),
          ('Escape', 'Back to the strips, or close the open page'),
        ]),
        const Padding(
          padding: EdgeInsets.symmetric(
            horizontal: AppDesign.spaceLg,
            vertical: AppDesign.spaceMd,
          ),
          child: ConsoleGroupTitle('Recorder'),
        ),
        ...lines([
          ('Space', 'Pause or resume the take'),
          ('Left / Right', 'Move 5 seconds. Hold Shift for 1 second'),
          ('Home / End', 'Go to the start or the end'),
          ('+ / -', 'Zoom'),
          ('Z', 'Show the loop or the whole take, and back'),
          ('F', 'Follow the position'),
          ('L', 'Loop on or off'),
          ('Up / Down', 'Select a track'),
          ('M / S', 'Mute or solo the selected track'),
          ('K', 'Add a marker'),
          ('[ / ]', 'Go to the previous or next marker'),
          (undo, 'Undo the last marker or loop change'),
          ('Click', 'Go there. Hold Shift to loop up to there'),
          ('Drag', 'Loop a part, or move its ends or a marker'),
          ('Double-click', 'Loop between two markers, or rename one'),
          ('Right-click', 'What you can do with it'),
          ('Ctrl+wheel', 'Zoom. Shift+wheel scrolls sideways'),
          ('Middle button', 'Drag the view'),
          ('Ctrl+click on S', 'Hear only that track'),
        ]),
      ],
    );
  }
}
