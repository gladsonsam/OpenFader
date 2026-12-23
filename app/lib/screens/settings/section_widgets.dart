part of '../settings.dart';

/// One subject, on a surface of its own under its title.
class _Section extends StatelessWidget {
  final String title;
  final String? note;
  final List<Widget> children;
  const _Section({required this.title, this.note, required this.children});

  @override
  Widget build(BuildContext context) => _Findable(
    label: title,
    child: ConsoleGroup(title: title, note: note, children: children),
  );
}

/// The subjects of a page.
class _Sections extends StatelessWidget {
  final List<Widget> children;
  const _Sections({required this.children});

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    spacing: AppDesign.spaceMd,
    children: children,
  );
}

/// The keys of a subject: under each other, or two in a row beside the
/// sidebar. Those in a row are equally tall.
class _Keys extends StatelessWidget {
  final List<Widget> children;
  const _Keys({required this.children});

  @override
  Widget build(BuildContext context) {
    final columns = _hasSidebar(MediaQuery.sizeOf(context)) ? 2 : 1;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceSm,
      children: [
        for (var from = 0; from < children.length; from += columns)
          IntrinsicHeight(
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              spacing: AppDesign.spaceSm,
              children: [
                for (var i = from; i < from + columns; i++)
                  Expanded(
                    child: i < children.length
                        ? children[i]
                        : const SizedBox.shrink(),
                  ),
              ],
            ),
          ),
      ],
    );
  }
}

/// What opens a section, alone or in a list of them.
class _SectionRow extends StatelessWidget {
  final IconData icon;
  final String label;
  final String? detail;
  final bool selected, chevron;

  /// Stands beside the open one, which has the bright name.
  final bool quiet;
  final VoidCallback onTap;
  const _SectionRow({
    required this.icon,
    required this.label,
    required this.onTap,
    this.detail,
    this.selected = false,
    this.chevron = false,
    this.quiet = false,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    // The open one has a bright name and a stripe at the left.
    final text = quiet && !selected ? p.mutedText : p.text;
    final muted = selected ? p.text : p.mutedText;
    return Semantics(
      button: true,
      selected: selected,
      label: detail == null ? label : '$label, $detail',
      excludeSemantics: true,
      onTap: onTap,
      child: InkWell(
        onTap: onTap,
        child: Ink(
          decoration: BoxDecoration(
            border: Border(
              left: BorderSide(
                color: selected ? p.text : Colors.transparent,
                width: AppDesign.spaceXs,
              ),
            ),
          ),
          padding: const EdgeInsets.fromLTRB(
            AppDesign.spaceSm,
            AppDesign.spaceXs,
            AppDesign.spaceMd,
            AppDesign.spaceXs,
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
                if (chevron) _EndIcon(Icons.chevron_right, color: muted),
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
      padding: const EdgeInsets.fromLTRB(
        AppDesign.spaceMd,
        AppDesign.spaceSm,
        AppDesign.spaceMd,
        0,
      ),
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
    reach: AppDesign.spaceSm,
    child: ConsolePreferenceRow(
      label: label,
      description: desc,
      inset: 0,
      minHeight: AppDesign.touchTarget,
      trailing: trailing,
    ),
  );
}

/// A key that does something or leads on, with its name at the left and what
/// it is for under it.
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
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return _Findable(
      label: label,
      child: _KeyBody(
        label: label,
        desc: desc,
        foreground: danger ? p.readable(p.mute) : null,
        end: _EndIcon(icon),
        onTap: () => _runSettingsAction(context, onTap),
      ),
    );
  }
}

/// The body of such a key.
class _KeyBody extends StatelessWidget {
  final String label;
  final String? desc;
  final Color? foreground;
  final bool selected;
  final Widget end;

  /// Empty space [end] has at its own right end.
  final double endAir;
  final VoidCallback? onTap;
  const _KeyBody({
    required this.label,
    this.desc,
    this.foreground,
    this.selected = false,
    required this.end,
    this.endAir = 0,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Semantics(
      button: true,
      selected: selected,
      child: Material(
        color: p.keyFill,
        clipBehavior: Clip.antiAlias,
        shape: RoundedRectangleBorder(
          borderRadius: AppDesign.actionCorners,
          side: BorderSide(
            color: selected ? p.selectedLine : p.keyBorder,
            width: selected ? p.selectedWidth : 1,
          ),
        ),
        child: InkWell(
          onTap: onTap,
          child: ConsolePreferenceRow(
            label: label,
            description: desc,
            foreground: foreground,
            minHeight: AppDesign.controlHeight,
            endAir: endAir,
            trailing: end,
          ),
        ),
      ),
    );
  }
}

class _ValueText extends StatelessWidget {
  final String text;
  const _ValueText(this.text);

  @override
  Widget build(BuildContext context) {
    final wide =
        MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint;
    return ConsoleShrink(
      child: Text(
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
      ),
    );
  }
}
