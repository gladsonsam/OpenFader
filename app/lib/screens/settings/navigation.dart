part of '../settings.dart';

class _Sidebar extends StatelessWidget {
  final SettingsSection active;
  final ValueChanged<SettingsSection> onSelect;
  final Widget search;

  /// In place of the sections while searching.
  final Widget? results;
  final VoidCallback onHome;
  final Future<void> Function()? onQuit;
  const _Sidebar({
    required this.active,
    required this.onSelect,
    required this.onHome,
    required this.search,
    this.results,
    this.onQuit,
  });

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return Container(
      width: 260,
      padding: const EdgeInsets.all(AppDesign.spaceMd),
      decoration: BoxDecoration(
        color: palette.headerBg,
        border: Border(right: BorderSide(color: palette.line)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          search,
          const SizedBox(height: AppDesign.spaceMd),
          Expanded(
            child:
                results ??
                SingleChildScrollView(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      ConsoleSections(
                        children: [
                          for (final s in SettingsSection.values)
                            _SectionRow(
                              icon: s.icon,
                              label: s.label,
                              selected: s == active,
                              onTap: () => onSelect(s),
                            ),
                        ],
                      ),
                    ],
                  ),
                ),
          ),
          if (onQuit != null) ...[
            const SizedBox(height: AppDesign.spaceMd),
            Align(
              alignment: Alignment.centerLeft,
              child: _SettingsQuit(onQuit: onQuit!),
            ),
          ],
        ],
      ),
    );
  }
}

class _OverviewBrand extends StatelessWidget {
  final VoidCallback onHome;
  const _OverviewBrand({required this.onHome});
  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    label: 'Open Connections home',
    child: GestureDetector(
      onTap: onHome,
      behavior: HitTestBehavior.opaque,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(4, 6, 4, 0),
        child: Row(
          children: [
            BrandLogo(size: 54, semanticsLabel: 'OpenFader'),
            SizedBox(width: 14),
            Text(
              'OpenFader',
              style: TextStyle(
                fontFamily: AppDesign.font,
                fontSize: AppDesign.controlLabel,
                fontWeight: FontWeight.w600,
                color: ConsolePalette.of(context).text,
              ),
            ),
          ],
        ),
      ),
    ),
  );
}

class _SettingsQuit extends StatelessWidget {
  const _SettingsQuit({required this.onQuit});
  final Future<void> Function() onQuit;

  @override
  Widget build(BuildContext context) => Tooltip(
    message: 'Stop recording and close the local recorder host',
    child: ConsoleButton(
      label: 'Quit OpenFader',
      icon: Icons.power_settings_new,
      variant: ConsoleButtonVariant.quiet,
      size: ConsoleButtonSize.regular,
      onPressed: onQuit,
    ),
  );
}
