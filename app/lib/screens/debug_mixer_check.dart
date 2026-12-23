import 'package:material_ui/material_ui.dart';

import '../core/mixer_check.dart';
import '../core/plain_error.dart';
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
    final result = check != null && !running;
    return ConsoleGroup(
      title: 'Check this mixer',
      children: [
        Row(
          spacing: AppDesign.spaceSm,
          children: [
            if (result)
              Icon(
                check.passed
                    ? Icons.check_circle_outline
                    : Icons.warning_amber_rounded,
                size: AppDesign.iconSize,
                color: consoleTextColor(
                  context,
                  check.passed
                      ? ConsoleTextTone.success
                      : ConsoleTextTone.warning,
                ),
              ),
            Expanded(
              child: Semantics(
                liveRegion: result,
                child: ConsoleText(switch (check) {
                  null => 'Only reads. Nothing on it changes.',
                  MixerCheck(running: true, total: 0) => 'Connecting',
                  MixerCheck(running: true, :final done, :final total) =>
                    '$done of $total settings',
                  MixerCheck(:final summary) => summary,
                }, tone: ConsoleTextTone.muted),
              ),
            ),
          ],
        ),
        ConsoleBusyBar(busy: running, value: check?.progress),
        if (check != null && check.affected.isNotEmpty)
          Column(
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
        ConsoleKeys(
          columns: check?.report == null ? 1 : 2,
          children: [
            ConsoleKey(
              label: running
                  ? 'Stop'
                  : result
                  ? 'Check again'
                  : 'Check',
              expand: true,
              onPressed: running ? onStop : onStart,
            ),
            if (check?.report != null)
              ConsoleKey(
                label: 'Save result',
                icon: Icons.download_outlined,
                expand: true,
                onPressed: () => _save(context),
              ),
          ],
        ),
      ],
    );
  }

  Future<void> _save(BuildContext context) async {
    var failed = '';
    try {
      if (!await onSave()) return;
    } catch (error) {
      failed = plainError(error, fallback: 'The result could not be saved.');
    }
    if (!context.mounted) return;
    showConsoleFeedback(
      context,
      failed.isEmpty ? 'Result saved' : failed,
      problem: failed.isNotEmpty,
    );
  }
}
