// What starting the app is doing, in the frame the start screen uses.
library;

import 'package:material_ui/material_ui.dart';

import '../core/plain_error.dart';
import '../screens/start.dart';
import '../ui/console.dart';
import 'boot_controller.dart';

class LaunchScreen extends StatelessWidget {
  final BootController controller;
  final VoidCallback? onRetry;

  const LaunchScreen({super.key, required this.controller, this.onRetry});

  @override
  Widget build(BuildContext context) => Scaffold(
    backgroundColor: ConsolePalette.of(context).background,
    body: SafeArea(
      child: ListenableBuilder(
        listenable: controller,
        builder: (context, _) {
          final error = controller.error;
          final steps = controller.stageLabels.length;
          return StartFrame(
            children: [
              ConsoleProgressCard(
                title: error == null ? 'Starting' : 'OpenFader did not start',
                step: controller.status,
                count: error != null || controller.done
                    ? ''
                    : '${controller.step + 1} of $steps',
                value: controller.progress,
                message: error == null
                    ? ''
                    : plainError(error, fallback: 'Close the app and open it again.'),
                failed: error != null,
                actions: [
                  if (error != null)
                    ConsoleButton(
                      label: 'Try again',
                      variant: ConsoleButtonVariant.primary,
                      size: ConsoleButtonSize.large,
                      onPressed: controller.running ? null : onRetry,
                    ),
                ],
              ),
            ],
          );
        },
      ),
    ),
  );
}
