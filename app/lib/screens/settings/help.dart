part of '../settings.dart';

const _repo = 'https://github.com/gladsonsam/OpenFader';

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
  final _OpenPage onOpen;
  const _HelpDetail({
    required this.store,
    required this.links,
    required this.toast,
    required this.onOpen,
  });

  @override
  Widget build(BuildContext context) {
    Widget page(SettingsSection section) =>
        _Row(section.label, onTap: (_) => onOpen(section));
    return ConsoleSections(
      children: [
        page(SettingsSection.connectionHelp),
        if (_KeyboardKeys.useful) page(SettingsSection.keyboard),
        _Row(
          'Report a bug',
          arrow: Icons.open_in_new,
          onTap: (_) => _openSite('$_repo/issues/new?labels=bug'),
        ),
        _Row(
          'Request a feature',
          arrow: Icons.open_in_new,
          onTap: (_) => _openSite('$_repo/issues/new?labels=enhancement'),
        ),
        for (final link in links)
          if (link.row == SettingsLinkPlace.help)
            _Row(link.label, onTap: (_) => link.onOpen()),
        if (store.mixes.unavailableReason == null)
          _Row(
            'Export diagnostics',
            arrow: Icons.download_outlined,
            onTap: (_) async {
              await store.exportDiagnostics();
              toast('Diagnostics exported');
            },
          ),
        page(SettingsSection.about),
      ],
    );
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

class _AboutDetail extends StatelessWidget {
  const _AboutDetail();

  @override
  Widget build(BuildContext context) => _Column([
    Padding(
      padding: const EdgeInsets.symmetric(
        horizontal: AppDesign.spaceLg,
        vertical: AppDesign.spaceSm,
      ),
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
    ConsoleSections(
      children: [
        _Row(
          'Source code',
          arrow: Icons.open_in_new,
          onTap: (_) => _openSite(_repo),
        ),
        _Row(
          'Contributors',
          arrow: Icons.open_in_new,
          onTap: (_) => _openSite('$_repo/graphs/contributors'),
        ),
        _Row(
          'Licences & credits',
          onTap: (_) => showConsoleDialog<void>(
            context,
            builder: (context) => const ConsoleToolPanel(
              title: 'Licences & credits',
              children: [
                Flexible(
                  child: SingleChildScrollView(
                    child: ConsoleText(
                      'OpenFader is free and open source. The project repository contains the current licence and contributor information.\n\n'
                      'Interface typeface: Barlow. Toolbar symbols and the OpenFader logo are vector artwork.',
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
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
    return ConsoleSections(
      children: [
        for (final (keys, does) in [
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
          ('Escape', 'Back to the strips, or close the open page'),
        ])
          Padding(
            padding: const EdgeInsets.symmetric(
              horizontal: AppDesign.spaceLg,
              vertical: AppDesign.spaceMd,
            ),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              spacing: AppDesign.spaceMd,
              children: [
                Expanded(flex: 2, child: ConsoleText(keys)),
                Expanded(
                  flex: 3,
                  child: ConsoleText(does, tone: ConsoleTextTone.muted),
                ),
              ],
            ),
          ),
      ],
    );
  }
}
