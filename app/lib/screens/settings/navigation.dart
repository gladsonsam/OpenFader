part of '../settings.dart';

class _Sidebar extends StatelessWidget {
  final List<SettingsSection> sections;
  final SettingsSection active;
  final ValueChanged<SettingsSection> onSelect;
  final Widget search;

  /// In place of the sections while searching.
  final Widget? results;
  final VoidCallback onHome;
  final Future<void> Function()? onQuit;
  const _Sidebar({
    required this.sections,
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
    // Without the height to hold still, the search moves with the sections.
    final short = AppDesign.landscapePhone(MediaQuery.sizeOf(context));
    return Container(
      width: short ? AppDesign.touchTarget * 5 : 260,
      padding: const EdgeInsets.all(AppDesign.spaceMd),
      decoration: BoxDecoration(
        color: palette.headerBg,
        border: Border(right: BorderSide(color: palette.line)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (!short || results != null) ...[
            search,
            const SizedBox(height: AppDesign.spaceMd),
          ],
          Expanded(
            child:
                results ??
                SingleChildScrollView(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      if (short) ...[
                        search,
                        const SizedBox(height: AppDesign.spaceMd),
                      ],
                      ConsoleSections(
                        children: [
                          for (final s in sections)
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
            _SettingsQuit(onQuit: onQuit!),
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
        padding: const EdgeInsets.only(left: AppDesign.spaceSm),
        child: Row(
          children: [
            BrandLogo(size: 54, semanticsLabel: 'OpenFader'),
            const SizedBox(width: AppDesign.spaceMd),
            Text(
              'OpenFader',
              style: AppDesign.text(
                family: AppDesign.font,
                size: AppDesign.controlLabel,
                weight: FontWeight.w600,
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
    child: ConsoleSections(
      children: [
        _SectionRow(
          icon: Icons.power_settings_new,
          label: 'Quit OpenFader',
          onTap: () => _runSettingsAction(context, onQuit),
        ),
      ],
    ),
  );
}
