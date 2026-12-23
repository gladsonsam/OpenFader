part of '../settings.dart';

class _Section extends StatelessWidget {
  final String title;
  final List<Widget> children;
  final bool first;
  const _Section({
    required this.title,
    required this.children,
    this.first = false,
  });

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Padding(
        padding: EdgeInsets.fromLTRB(
          AppDesign.spaceXs,
          first ? 0 : AppDesign.spaceLg,
          AppDesign.spaceXs,
          AppDesign.spaceSm,
        ),
        child: ConsoleText(
          title,
          role: ConsoleTextRole.smallLabel,
          tone: ConsoleTextTone.muted,
          weight: FontWeight.w600,
        ),
      ),
      _Findable(
        label: title,
        child: ConsoleSections(children: children),
      ),
    ],
  );
}

/// What opens a section, alone or in a list of them.
class _SectionRow extends StatelessWidget {
  final IconData icon;
  final String label;
  final String? detail;
  final bool selected, chevron;
  final VoidCallback onTap;
  const _SectionRow({
    required this.icon,
    required this.label,
    required this.onTap,
    this.detail,
    this.selected = false,
    this.chevron = false,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final text = selected ? p.onAccent : p.text;
    final muted = selected ? p.onAccent : p.mutedText;
    return Semantics(
      button: true,
      selected: selected,
      label: detail == null ? label : '$label, $detail',
      excludeSemantics: true,
      onTap: onTap,
      child: InkWell(
        onTap: onTap,
        child: Ink(
          color: selected ? p.accentFill : null,
          padding: const EdgeInsets.symmetric(
            horizontal: AppDesign.spaceMd,
            vertical: AppDesign.spaceXs,
          ),
          child: ConstrainedBox(
            constraints: const BoxConstraints(minHeight: AppDesign.touchTarget),
            child: Row(
              children: [
                _SettingsIcon(icon, size: AppDesign.iconSize, color: muted),
                const SizedBox(width: AppDesign.spaceMd),
                Expanded(
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        label,
                        style: AppDesign.type(
                          AppDesign.controlLabel,
                          color: text,
                          weight: FontWeight.w500,
                        ),
                      ),
                      if (detail case final detail?)
                        Text(
                          detail,
                          style: AppDesign.type(
                            AppDesign.caption,
                            color: muted,
                          ),
                        ),
                    ],
                  ),
                ),
                if (chevron)
                  _SettingsIcon(
                    Icons.chevron_right,
                    size: AppDesign.iconSize,
                    color: muted,
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _Note extends StatelessWidget {
  final String text;
  const _Note(this.text);

  @override
  Widget build(BuildContext context) {
    final wide =
        MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint;
    return Padding(
      padding: EdgeInsets.fromLTRB(4, wide ? 14 : 12, 4, 0),
      child: Text(
        text,
        style: AppDesign.text(
          family: AppDesign.font,
          size: wide ? 14 : 14,
          height: wide ? 1.5 : 22 / 15,
          color: ConsolePalette.of(context).panFill,
        ),
      ),
    );
  }
}

class _PrefRow extends StatelessWidget {
  final String label;
  final String? desc;
  final Widget trailing;
  const _PrefRow({required this.label, this.desc, required this.trailing});

  @override
  Widget build(BuildContext context) => _Findable(
    label: label,
    child: ConsolePreferenceRow(
      label: label,
      description: desc,
      trailing: trailing,
    ),
  );
}

class _ActionRow extends StatelessWidget {
  final String label;
  final String? desc;
  final bool danger;
  final IconData icon;
  final FutureOr<void> Function() onTap;
  const _ActionRow({
    required this.label,
    this.desc,
    this.danger = false,
    this.icon = Icons.chevron_right,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    label: label,
    onTap: () => _runSettingsAction(context, onTap),
    child: InkWell(
      onTap: () => _runSettingsAction(context, onTap),
      child: _Findable(
        label: label,
        child: ConsolePreferenceRow(
          label: label,
          description: desc,
          foreground: danger
              ? ConsolePalette.of(context).readable(
                  ConsolePalette.of(context).mute,
                )
              : null,
          trailing: _SettingsIcon(
            icon,
            size: AppDesign.iconSize,
            color: ConsolePalette.of(context).mutedText,
          ),
        ),
      ),
    ),
  );
}

class _ValueText extends StatelessWidget {
  final String text;
  const _ValueText(this.text);

  @override
  Widget build(BuildContext context) {
    final wide =
        MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint;
    return Text(
      text,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      style: AppDesign.text(
        family: AppDesign.font,
        size: wide ? 17 : 16,
        height: wide ? 1.3 : 24 / 18,
        color: ConsolePalette.of(context).mutedText,
        features: const [FontFeature.tabularFigures()],
      ),
    );
  }
}
