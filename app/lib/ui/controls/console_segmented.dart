import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../layout/console_sections.dart';
import '../text/console_text.dart';
import 'console_key.dart';

/// Horizontal row of flat keys that share the width equally; the selected
/// key is on. Use for switching between sibling views of one page.
class ConsoleTabStrip<T> extends StatelessWidget {
  final List<(T, String)> tabs;
  final T selected;
  final ValueChanged<T> onSelected;
  const ConsoleTabStrip({
    super.key,
    required this.tabs,
    required this.selected,
    required this.onSelected,
  });

  @override
  Widget build(BuildContext context) {
    return ConsoleSectionRow(
      children: [
        for (final (value, label) in tabs)
          Expanded(
            child: ConsoleKey(
              section: true,
              label: label,
              toggle: true,
              on: value == selected,
              tone: ConsoleKeyTone.accent,
              onPressed: () {
                if (value != selected) onSelected(value);
              },
            ),
          ),
      ],
    );
  }
}

/// Compact left-aligned tabs with an icon and an accent underline on the
/// selected tab. Use for switching views inside a panel or dialog, where a
/// row of [ConsoleTabStrip] keys would outweigh the content.
class ConsoleTabBar<T> extends StatelessWidget {
  final List<(T, IconData, String)> tabs;
  final T selected;
  final ValueChanged<T> onSelected;
  const ConsoleTabBar({
    super.key,
    required this.tabs,
    required this.selected,
    required this.onSelected,
  });

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return Row(
      spacing: AppDesign.spaceXs,
      children: [
        for (final (value, icon, label) in tabs)
          Flexible(
            child: _ConsoleTab(
              icon: icon,
              label: label,
              on: value == selected,
              palette: palette,
              onTap: () {
                if (value != selected) onSelected(value);
              },
            ),
          ),
      ],
    );
  }
}

class _ConsoleTab extends StatelessWidget {
  final IconData icon;
  final String label;
  final bool on;
  final ConsolePalette palette;
  final VoidCallback onTap;
  const _ConsoleTab({
    required this.icon,
    required this.label,
    required this.on,
    required this.palette,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final color = on ? palette.text : palette.mutedText;
    return Semantics(
      button: true,
      selected: on,
      label: label,
      excludeSemantics: true,
      onTap: onTap,
      child: InkWell(
        onTap: onTap,
        borderRadius: AppDesign.actionCorners,
        child: Container(
          height: AppDesign.touchTarget,
          padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceSm),
          decoration: BoxDecoration(
            border: Border(
              bottom: BorderSide(
                color: on ? palette.accent : Colors.transparent,
                width: AppDesign.keyEdgeBand - AppDesign.keyHairline,
              ),
            ),
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            spacing: AppDesign.spaceSm,
            children: [
              Icon(icon, size: AppDesign.sectionTitle, color: color),
              Flexible(
                child: ConsoleText(
                  label,
                  weight: FontWeight.w600,
                  tone: on ? ConsoleTextTone.normal : ConsoleTextTone.muted,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
