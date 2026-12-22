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
        border: Border(
          right: BorderSide(color: palette.line),
        ),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          search,
          const SizedBox(height: AppDesign.spaceMd),
          Expanded(
            child: results ?? SingleChildScrollView(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  for (final s in SettingsSection.values)
                    Padding(
                      padding: const EdgeInsets.only(bottom: 8),
                      child: Semantics(
                        button: true,
                        selected: s == active,
                        label: s.label,
                        onTap: () => onSelect(s),
                        child: GestureDetector(
                          onTap: () => onSelect(s),
                          behavior: HitTestBehavior.opaque,
                          child: CustomPaint(
                            painter: s == active
                                ? RubberKeyPainter(
                                    skin: RubberKeySkin.resolve(
                                      palette,
                                      tone: ConsoleKeyTone.accent,
                                      on: true,
                                    ),
                                  )
                                : null,
                            child: Container(
                              padding: const EdgeInsets.symmetric(
                                horizontal: 12,
                                vertical: 12,
                              ),
                              constraints: const BoxConstraints(minHeight: 56),
                              child: Row(
                                children: [
                                  _SettingsIcon(
                                    s.icon,
                                    size: 22,
                                    color: s == active
                                        ? palette.onAccent
                                        : palette.mutedText,
                                  ),
                                  const SizedBox(width: AppDesign.spaceLg),
                                  Expanded(
                                    child: Text(
                                      s.label,
                                      style: TextStyle(
                                        fontFamily: AppDesign.font,
                                        fontSize: AppDesign.controlLabel,
                                        fontWeight: FontWeight.w500,
                                        color: s == active
                                            ? palette
                                                  .onAccent
                                            : palette
                                                  .mutedText,
                                      ),
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          ),
                        ),
                      ),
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
                SizedBox(width: 54, height: 54, child: SvgPictureAssetLogo()),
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
          )));
}

class SvgPictureAssetLogo extends StatelessWidget {
  const SvgPictureAssetLogo({super.key});
  @override
  Widget build(BuildContext context) => SvgPicture.asset(
        'assets/brand/open-fader-logo.svg',
        semanticsLabel: 'OpenFader',
      );
}

class _OverviewCard extends StatelessWidget {
  final SettingsSection section;
  final FutureOr<void> Function() onTap;
  const _OverviewCard({required this.section, required this.onTap});

  @override
  Widget build(BuildContext context) => Semantics(
        button: true,
        label: section.label,
        onTap: () => _runSettingsAction(context, onTap),
        child: GestureDetector(
          onTap: () => _runSettingsAction(context, onTap),
          behavior: HitTestBehavior.opaque,
          child: Container(
            padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
            constraints: const BoxConstraints(minHeight: 64),
            decoration: BoxDecoration(
              color: ConsolePalette.of(context).chip,
              borderRadius: BorderRadius.circular(12),
            ),
            child: Row(
              children: [
                _SettingsIcon(
                  section.icon,
                  size: 24,
                  color: ConsolePalette.of(context).mutedText,
                ),
                const SizedBox(width: AppDesign.spaceLg),
                Expanded(
                  child: Text(
                    section.label,
                    style: TextStyle(
                      fontFamily: AppDesign.font,
                      fontSize: AppDesign.rowLabel,
                      fontWeight: FontWeight.w500,
                      color: ConsolePalette.of(context).text,
                    ),
                  ),
                ),
                _SettingsIcon(
                  Icons.chevron_right,
                  size: 24,
                  color: ConsolePalette.of(context).mutedText,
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
