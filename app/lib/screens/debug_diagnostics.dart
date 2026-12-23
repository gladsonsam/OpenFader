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
    Widget text(String value) =>
        Padding(padding: AppDesign.panelPadding, child: Text(value, style: style));
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        ConsoleSectionTitle(
          'Provider diagnostics${data == null ? '' : ', ${data.driver}'}',
        ),
        ConsoleSections(
          children: [
            if (data == null)
              text('Nothing received yet. Tap Refresh to ask again.')
            else ...[
              text(data.description),
              if (data.supported) ...[
                ConsoleSectionRow(
                  children: [
                    Expanded(
                      child: ConsoleKey(
                        label: 'Previous',
                        semanticLabel: 'Previous values',
                        section: true,
                        onPressed: data.offset > 0
                            ? () => onPage(
                                (data.offset - 64).clamp(0, data.total),
                              )
                            : null,
                      ),
                    ),
                    Expanded(
                      child: ConsoleKey(
                        label: 'Next',
                        semanticLabel: 'Next values',
                        section: true,
                        onPressed:
                            data.rows.isNotEmpty &&
                                data.offset + data.rows.length < data.total
                            ? () => onPage(data.offset + data.rows.length)
                            : null,
                      ),
                    ),
                  ],
                ),
                text(
                  '${data.total == 0 ? 0 : data.offset + 1}–${data.offset + data.rows.length} of ${data.total} received entries',
                ),
                for (final row in data.rows)
                  Padding(
                    padding: AppDesign.panelPadding,
                    child: SelectableText(
                      '${row.key}${row.label == null ? '' : ', ${row.label}'}\n${row.value}\n${row.status}',
                      style: style,
                    ),
                  ),
              ],
            ],
          ],
        ),
      ],
    );
  }
}
