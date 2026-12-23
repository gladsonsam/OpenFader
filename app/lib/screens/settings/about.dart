part of '../settings.dart';

class _AboutDetail extends StatelessWidget {
  final SettingsStore store;
  final void Function(String) toast;
  const _AboutDetail({required this.store, required this.toast});

  /// Only computers can run plugins.
  static bool get _hasPlugins =>
      !kIsWeb &&
      (defaultTargetPlatform == TargetPlatform.linux ||
          defaultTargetPlatform == TargetPlatform.macOS ||
          defaultTargetPlatform == TargetPlatform.windows);

  static const _repo = 'https://github.com/gladsonsam/OpenFader';

  Future<void> _open(String url) async {
    final uri = Uri.parse(url);
    if (!await launchUrl(uri, mode: LaunchMode.externalApplication)) {
      throw 'Could not open $url';
    }
  }

  @override
  Widget build(BuildContext context) {
    final wide =
        MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (!wide)
          Padding(
            padding: const EdgeInsets.only(
              left: AppDesign.spaceSm,
              bottom: AppDesign.spaceMd,
            ),
            child: Row(
              children: [
                BrandLogo(size: 64, semanticsLabel: 'OpenFader'),
                const SizedBox(width: AppDesign.spaceMd),
                Text(
                  'OpenFader',
                  style: AppDesign.text(
                    family: AppDesign.font,
                    size: AppDesign.pageTitle,
                    weight: FontWeight.w600,
                    color: ConsolePalette.of(context).text,
                  ),
                ),
              ],
            ),
          ),
        _Sections(
          children: [
            _Section(
              title: 'Support',
              children: [
                _Keys(
                  children: [
                    _ActionRow(
                      label: 'Report a bug',
                      icon: Icons.open_in_new,
                      onTap: () => _open('$_repo/issues/new?labels=bug'),
                    ),
                    _ActionRow(
                      label: 'Request a feature',
                      icon: Icons.open_in_new,
                      onTap: () =>
                          _open('$_repo/issues/new?labels=enhancement'),
                    ),
                    if (store.mixes.unavailableReason == null)
                      _ActionRow(
                        label: 'Export diagnostics',
                        desc: 'App settings and counts. No mixer addresses or mix contents.',
                        icon: Icons.download_outlined,
                        onTap: () async {
                          await store.exportDiagnostics();
                          toast('Diagnostics exported');
                        },
                      ),
                  ],
                ),
              ],
            ),
            _Section(
              title: 'Connection help',
              children: [
                ConsoleSectionColumn(
                  children: [
                    _HelpAccordion(
                      title: 'My mixer does not appear',
                      body: 'Connect this device and the mixer or computer to the same network. Tap Search on Connections.\n\nIf it is not found, connect by address. The mixer shows its address in its network settings.\n\nTo join a computer that runs OpenFader, tap Add device on that computer and scan the code.',
                    ),
                    _HelpAccordion(
                      title: 'A mixer will not reconnect',
                      body: 'Check that the mixer is on and that its address has not changed. Then open Connections and connect again.',
                    ),
                  ],
                ),
              ],
            ),
            if (_KeyboardKeys.useful)
              const _Section(title: 'Keyboard', children: [_KeyboardKeys()]),
            _Section(
              title: 'Project',
              children: [
                _Keys(
                  children: [
                    _ActionRow(
                      label: 'Source code',
                      icon: Icons.open_in_new,
                      onTap: () => _open(_repo),
                    ),
                    _ActionRow(
                      label: 'Contributors',
                      icon: Icons.open_in_new,
                      onTap: () => _open('$_repo/graphs/contributors'),
                    ),
                    _ActionRow(
                      label: 'Licences & credits',
                      icon: Icons.chevron_right,
                      onTap: () => showConsoleDialog<void>(
                        context,
                        builder: (context) => ConsoleDialog(
                          title: 'Licences & credits',
                          content: Column(
                            mainAxisSize: MainAxisSize.min,
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                'OpenFader is free and open source. The project repository contains the current licence and contributor information.',
                                style: AppDesign.text(
                                  family: AppDesign.font,
                                  size: AppDesign.rowLabel,
                                  height: 1.5,
                                  color: ConsolePalette.of(context).mutedText,
                                ),
                              ),
                              const SizedBox(height: AppDesign.spaceMd),
                              Text(
                                'Interface typeface: Barlow. Toolbar symbols and the OpenFader logo are vector artwork.',
                                style: AppDesign.text(
                                  family: AppDesign.font,
                                  size: AppDesign.rowLabel,
                                  height: 1.5,
                                  color: ConsolePalette.of(context).mutedText,
                                ),
                              ),
                              if (_hasPlugins) ...[
                                const SizedBox(height: AppDesign.spaceMd),
                                Text(
                                  'VST is a registered trademark of Steinberg Media Technologies GmbH.',
                                  style: AppDesign.text(
                                    family: AppDesign.font,
                                    size: AppDesign.rowLabel,
                                    height: 1.5,
                                    color: ConsolePalette.of(context).mutedText,
                                  ),
                                ),
                              ],
                              const SizedBox(height: AppDesign.spaceLg),
                              ConsoleFocus(
                                onTap: () => _runSettingsAction(
                                  context,
                                  () => _open(_repo),
                                ),
                                child: GestureDetector(
                                  onTap: () => _runSettingsAction(
                                    context,
                                    () => _open(_repo),
                                  ),
                                  child: Text(
                                    'Open project repository',
                                    style: AppDesign.text(
                                      family: AppDesign.font,
                                      size: AppDesign.rowLabel,
                                      weight: FontWeight.w600,
                                      color: ConsolePalette.of(context).accent,
                                    ),
                                  ),
                                ),
                              ),
                            ],
                          ),
                          actions: [
                            ConsoleButton(
                              label: 'Close',
                              variant: ConsoleButtonVariant.quiet,
                              size: ConsoleButtonSize.regular,
                              onPressed: () => Navigator.pop(context),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ],
                ),
              ],
            ),
          ],
        ),
        const Spacer(),
        Padding(
          padding: const EdgeInsets.only(top: AppDesign.spaceLg),
          child: Text(
            'Made by Gladson Sam',
            textAlign: TextAlign.center,
            style: AppDesign.text(
              family: AppDesign.font,
              size: wide ? 18 : 13,
              height: wide ? 24 / 18 : 18 / 13,
              color: ConsolePalette.of(context).panFill,
            ),
          ),
        ),
      ],
    );
  }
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
    return ConsoleSectionColumn(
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
            padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceSm),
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

class _HelpAccordion extends StatefulWidget {
  final String title;
  final String body;
  const _HelpAccordion({required this.title, required this.body});

  @override
  State<_HelpAccordion> createState() => _HelpAccordionState();
}

class _HelpAccordionState extends State<_HelpAccordion> {
  bool _expanded = false;

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final wide =
        MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Semantics(
          button: true,
          expanded: _expanded,
          label: widget.title,
          excludeSemantics: true,
          onTap: () => setState(() => _expanded = !_expanded),
          child: InkWell(
            onTap: () => setState(() => _expanded = !_expanded),
            child: ConsolePreferenceRow(
              inset: 0,
              label: widget.title,
              trailing: ConsoleEndIcon(
                _expanded ? Icons.expand_more : Icons.chevron_right,
                child: RotatedBox(
                  quarterTurns: _expanded ? 1 : 0,
                  child: const _SettingsIcon(Icons.chevron_right),
                ),
              ),
            ),
          ),
        ),
        if (_expanded)
          Padding(
            padding: const EdgeInsets.only(bottom: AppDesign.spaceMd),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                for (final (index, paragraph)
                    in widget.body.split('\n\n').indexed) ...[
                  if (index > 0) const SizedBox(height: AppDesign.spaceMd),
                  Text(
                    paragraph,
                    style: AppDesign.text(
                      family: AppDesign.font,
                      size: AppDesign.body,
                      height: wide ? 1.5 : 22 / 15,
                      color: palette.mutedText,
                    ),
                  ),
                ],
              ],
            ),
          ),
      ],
    );
  }
}
