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
            padding: EdgeInsets.fromLTRB(4, 2, 4, 12),
            child: Row(
              children: [
                BrandLogo(size: 64, semanticsLabel: 'OpenFader'),
                SizedBox(width: 18),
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
        _Section(
          first: true,
          title: 'Support',
          children: [
            _LinkRow(
              label: 'Report a bug',
              onTap: () => _open('$_repo/issues/new?labels=bug'),
            ),
            _LinkRow(
              label: 'Request a feature',
              onTap: () => _open('$_repo/issues/new?labels=enhancement'),
            ),
            _LinkRow(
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
        _Section(
          title: 'Connection help',
          children: [
            _HelpAccordion(
              title: 'My mixer does not appear',
              body: 'Connect this device and the mixer or server to the same network. Use Discover on Connections. Enable app or browser access on the hosting computer for server discovery.\n\nYou can also add a mixer or app server manually with its address.',
            ),
            _HelpAccordion(
              title: 'A mixer will not reconnect',
              body: 'Check the mixer is powered on and its network address has not changed. Try a fresh connection from the Connections screen.',
            ),
          ],
        ),
        _Section(
          title: 'Project',
          children: [
            _LinkRow(label: 'Source code', onTap: () => _open(_repo)),
            _LinkRow(
              label: 'Contributors',
              onTap: () => _open('$_repo/graphs/contributors'),
            ),
            _LinkRow(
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
                      GestureDetector(
                        onTap: () =>
                            _runSettingsAction(context, () => _open(_repo)),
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
        const Spacer(),
        Padding(
          padding: EdgeInsets.only(top: wide ? 18 : 16),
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

class _LinkRow extends StatelessWidget {
  final String label;
  final String? desc;
  final IconData icon;
  final FutureOr<void> Function() onTap;
  const _LinkRow({
    required this.label,
    this.desc,
    this.icon = Icons.open_in_new,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final wide =
        MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint;
    return Semantics(
      button: true,
      label: label,
      onTap: () => _runSettingsAction(context, onTap),
      child: GestureDetector(
        onTap: () => _runSettingsAction(context, onTap),
        behavior: HitTestBehavior.opaque,
        child: _Findable(
          label: label,
          child: Container(
            constraints: BoxConstraints(minHeight: wide ? 96 : 76),
            padding: EdgeInsets.symmetric(
              horizontal: 16,
              vertical: wide ? 22 : 16,
            ),
            child: Row(
              children: [
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        label,
                        style: AppDesign.text(
                          family: AppDesign.font,
                          size: AppDesign.rowLabel,
                          height: wide ? 1.25 : 24 / 18,
                          weight: FontWeight.w500,
                          color: palette.text,
                        ),
                      ),
                      if (desc != null) ...[
                        SizedBox(height: wide ? 7 : 4),
                        Text(
                          desc!,
                          style: AppDesign.text(
                            family: AppDesign.font,
                            size: AppDesign.body,
                            height: wide ? 1.4 : 21 / 15,
                            color: palette.mutedText,
                          ),
                        ),
                      ],
                    ],
                  ),
                ),
                const SizedBox(width: AppDesign.spaceLg),
                _SettingsIcon(icon, size: 22, color: palette.mutedText),
              ],
            ),
          ),
        ),
      ),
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
          child: InkWell(
            onTap: () => setState(() => _expanded = !_expanded),
            child: Container(
              constraints: BoxConstraints(minHeight: wide ? 88 : 70),
              padding: EdgeInsets.symmetric(
                horizontal: 16,
                vertical: wide ? 24 : 18,
              ),
              child: Row(
                children: [
                  Expanded(
                    child: Text(
                      widget.title,
                      style: AppDesign.text(
                        family: AppDesign.font,
                        size: AppDesign.rowLabel,
                        height: 1.2,
                        weight: FontWeight.w500,
                        color: palette.text,
                      ),
                    ),
                  ),
                  const SizedBox(width: 20),
                  RotatedBox(
                    quarterTurns: _expanded ? 1 : 0,
                    child: const _SettingsIcon(Icons.chevron_right),
                  ),
                ],
              ),
            ),
          ),
        ),
        if (_expanded)
          Padding(
            padding: EdgeInsets.fromLTRB(
              wide ? 26 : 16,
              0,
              wide ? 26 : 16,
              wide ? 24 : 18,
            ),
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
