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
    final result = check != null && !running;
    return ConsoleSections(
      children: [
        Stack(
          children: [
            Padding(
              padding: AppDesign.panelPadding,
              child: Row(
                spacing: AppDesign.spaceMd,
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
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        const ConsoleText(
                          'Check this mixer',
                          role: ConsoleTextRole.controlLabel,
                          weight: FontWeight.w600,
                        ),
                        Semantics(
                          liveRegion: result,
                          child: ConsoleText(
                            switch (check) {
                              null => 'Only reads. Nothing on it changes.',
                              MixerCheck(running: true, total: 0) =>
                                'Connecting',
                              MixerCheck(
                                running: true,
                                :final done,
                                :final total,
                              ) =>
                                '$done of $total settings',
                              MixerCheck(:final summary) => summary,
                            },
                            tone: ConsoleTextTone.muted,
                          ),
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            ),
            Positioned(
              left: 0,
              right: 0,
              bottom: 0,
              child: ConsoleBusyBar(busy: running, value: check?.progress),
            ),
          ],
        ),
        if (check != null && check.affected.isNotEmpty)
          Padding(
            padding: AppDesign.panelPadding,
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
        ConsoleSectionRow(
          children: [
            Expanded(
              child: ConsoleKey(
                label: running
                    ? 'Stop'
                    : result
                    ? 'Check again'
                    : 'Check',
                section: true,
                onPressed: running ? onStop : onStart,
              ),
            ),
            if (check?.report != null)
              Expanded(
                child: ConsoleKey(
                  label: 'Save result',
                  icon: Icons.download_outlined,
                  section: true,
                  onPressed: () => _save(context),
                ),
              ),
          ],
        ),
      ],
    );
  }

  Future<void> _save(BuildContext context) async {
    var saved = false;
    try {
      if (!await onSave()) return;
      saved = true;
    } catch (_) {
      // Told below.
    }
    if (!context.mounted) return;
    showConsoleFeedback(
      context,
      saved ? 'Result saved' : 'The result could not be saved',
      problem: !saved,
    );
  }
}
