import 'package:material_ui/material_ui.dart';

import '../core/mixer_check.dart';
import '../ui/console.dart';

/// More lines than this are only in the saved result.
const _shownFunctions = 8;

class DebugMixerCheck extends StatelessWidget {
  final MixerCheck? check;
  final VoidCallback onStart, onStop;
  final Future<bool> Function() onSave;

  const DebugMixerCheck({
    super.key,
    required this.check,
    required this.onStart,
    required this.onStop,
    required this.onSave,
  });

  @override
  Widget build(BuildContext context) {
    final check = this.check;
    final running = check?.running ?? false;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        ConsolePreferenceRow(
          label: 'Check this mixer',
          description: switch (check) {
            null => 'Compares the mixer with what OpenFader expects. Changes nothing on it.',
            MixerCheck(running: true, total: 0) => 'Connecting',
            MixerCheck(running: true, :final done, :final total) => '$done of $total settings',
            MixerCheck(:final summary) => summary,
          },
          trailing: ConsoleButton(
            label: running ? 'Stop' : 'Check',
            onPressed: running ? onStop : onStart,
          ),
        ),
        if (running)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceLg),
            child: ConsoleProgressBar(
              value: check?.progress,
              label: 'Checking the mixer',
            ),
          ),
        if (check != null && check.affected.isNotEmpty)
          Padding(
            padding: const EdgeInsets.fromLTRB(
              AppDesign.spaceLg,
              0,
              AppDesign.spaceLg,
              AppDesign.spaceSm,
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                for (final line in check.affected.take(_shownFunctions))
                  ConsoleText(line, role: ConsoleTextRole.body),
                if (check.affected.length > _shownFunctions)
                  ConsoleText(
                    'and ${check.affected.length - _shownFunctions} more in the saved result',
                    role: ConsoleTextRole.body,
                  ),
              ],
            ),
          ),
        if (check?.report != null)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceLg),
            child: Align(
              alignment: Alignment.centerLeft,
              child: ConsoleButton(
                label: 'Save result',
                icon: Icons.download_outlined,
                onPressed: () => _save(context),
              ),
            ),
          ),
      ],
    );
  }

  Future<void> _save(BuildContext context) async {
    var text = 'The result could not be saved';
    try {
      if (!await onSave()) return;
      text = 'Result saved';
    } catch (_) {
      // The message above tells it.
    }
    if (context.mounted) {
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(text)));
    }
  }
}
