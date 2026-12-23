// What starting the app is doing. It begins as the start screen of the system
// ends: the mark alone, in the middle.
library;

import 'package:material_ui/material_ui.dart';

import '../core/plain_error.dart';
import '../screens/start.dart';
import '../ui/console.dart';
import 'boot_controller.dart';

/// The mark as every system draws it before the first frame, so that nothing
/// moves when the app takes over.
class LaunchMark extends StatelessWidget {
  /// The start screens of all systems are made for this size.
  static const size = 128.0;

  /// Under the mark, without moving it.
  final Widget? below;
  final String label;
  const LaunchMark({
    super.key,
    this.below,
    this.label = 'OpenFader is starting',
  });

  @override
  Widget build(BuildContext context) => Scaffold(
    backgroundColor: ConsolePalette.of(context).background,
    // A keyboard does not move it either.
    resizeToAvoidBottomInset: false,
    body: Stack(
      children: [
        Center(
          child: BrandLogo(size: size, semanticsLabel: label),
        ),
        if (below case final below?)
          Align(
            alignment: Alignment.center,
            child: Padding(
              padding: const EdgeInsets.only(top: size + AppDesign.spaceXl * 2),
              child: SizedBox(width: size, child: below),
            ),
          ),
      ],
    ),
  );
}

class LaunchScreen extends StatefulWidget {
  final BootController controller;
  final VoidCallback? onRetry;

  const LaunchScreen({super.key, required this.controller, this.onRetry});

  @override
  State<LaunchScreen> createState() => _LaunchScreenState();
}

class _LaunchScreenState extends State<LaunchScreen> {
  /// A start is mostly over before one could read what it does.
  static const _quiet = Duration(seconds: 3);
  bool _long = false;

  @override
  void initState() {
    super.initState();
    Future<void>.delayed(_quiet, () {
      if (mounted) setState(() => _long = true);
    });
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.controller,
    builder: (context, _) {
      final controller = widget.controller;
      final error = controller.error;
      if (error == null) {
        return LaunchMark(
          below: _long
              ? ConsoleProgressBar(
                  value: controller.progress,
                  label: controller.status,
                )
              : null,
        );
      }
      return Scaffold(
        backgroundColor: ConsolePalette.of(context).background,
        body: SafeArea(
          child: StartFrame(
            children: [
              ConsoleProgressCard(
                title: 'OpenFader did not start',
                step: controller.status,
                message: plainError(
                  error,
                  fallback: 'Close the app and open it again.',
                ),
                failed: true,
                actions: [
                  ConsoleButton(
                    label: 'Try again',
                    variant: ConsoleButtonVariant.primary,
                    size: ConsoleButtonSize.large,
                    onPressed: controller.running ? null : widget.onRetry,
                  ),
                ],
              ),
            ],
          ),
        ),
      );
    },
  );
}
