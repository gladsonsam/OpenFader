import 'package:material_ui/material_ui.dart';

import '../core/provider_diagnostics.dart';
import '../ui/console.dart';

class DebugDiagnostics extends StatelessWidget {
  final ProviderDiagnostics? snapshot;
  final ValueChanged<int> onPage;

  const DebugDiagnostics({
    super.key,
    required this.snapshot,
    required this.onPage,
  });

  @override
  Widget build(BuildContext context) {
    final data = snapshot;
    final palette = ConsolePalette.of(context);
    final style = AppDesign.text(
      family: 'monospace',
      size: AppDesign.minorText,
      height: 1.45,
      color: palette.text,
    );
    if (data == null || !data.supported) {
      return ConsoleGroup(
        title: 'From the mixer',
        note: data?.driver,
        children: [
          Text(
            data?.description ??
                'Nothing received yet. Tap Refresh to ask again.',
            style: style,
          ),
        ],
      );
    }
    final last = data.offset + data.rows.length;
    return ConsoleGroup(
      title: 'From the mixer',
      note: '${data.driver}, ${data.description}',
      children: [
        ConsoleKeys(
          columns: 2,
          children: [
            ConsoleKey(
              label: 'Previous',
              semanticLabel: 'Previous values',
              icon: Icons.chevron_left,
              expand: true,
              onPressed: data.offset > 0
                  ? () => onPage((data.offset - 64).clamp(0, data.total))
                  : null,
            ),
            ConsoleKey(
              label: 'Next',
              semanticLabel: 'Next values',
              icon: Icons.chevron_right,
              expand: true,
              onPressed: data.rows.isNotEmpty && last < data.total
                  ? () => onPage(last)
                  : null,
            ),
          ],
        ),
        ConsoleText(
          '${data.total == 0 ? 0 : data.offset + 1}–$last of ${data.total} values',
          tone: ConsoleTextTone.muted,
        ),
        for (final (index, row) in data.rows.indexed) ...[
          if (index > 0) const ConsoleSectionLine(),
          SelectableText(
            '${row.key}${row.label == null ? '' : ', ${row.label}'}\n${row.value}\n${row.status}',
            style: style,
          ),
        ],
      ],
    );
  }
}
