import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../text/console_text.dart';
import 'console_panel.dart';

/// A bounded interstitial for a surface with no usable content yet.
/// Loading reflects caller-owned state; this widget never schedules polling.
class ConsoleStatus extends StatelessWidget {
  final String label;
  final IconData icon;
  final bool loading;
  final Widget? action;

  /// Optional reason or next step under the label.
  final String? detail;

  /// False drops the panel frame, for an empty state inside a panel.
  final bool framed;

  const ConsoleStatus({
    super.key,
    required this.label,
    this.icon = Icons.tune_rounded,
    this.loading = false,
    this.action,
    this.detail,
    this.framed = true,
  });

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return Center(
      child: SingleChildScrollView(
        padding: AppDesign.pagePadding,
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: AppDesign.dialogMaxWidth),
          child: Semantics(
            liveRegion: true,
            child: _frame(
              Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  ExcludeSemantics(
                    child: Icon(
                      icon,
                      size: AppDesign.touchTarget,
                      color: loading ? palette.accent : palette.mutedText,
                    ),
                  ),
                  const SizedBox(height: AppDesign.spaceMd),
                  ConsoleText(
                    label,
                    role: ConsoleTextRole.sectionTitle,
                    textAlign: TextAlign.center,
                  ),
                  if (detail != null) ...[
                    const SizedBox(height: AppDesign.spaceXs),
                    ConsoleText(
                      detail!,
                      tone: ConsoleTextTone.muted,
                      textAlign: TextAlign.center,
                    ),
                  ],
                  if (loading) ...[
                    const SizedBox(height: AppDesign.spaceLg),
                    SizedBox(
                      width: AppDesign.touchTarget * 3,
                      child: TickerMode(
                        enabled: !MediaQuery.disableAnimationsOf(context),
                        child: LinearProgressIndicator(
                          color: palette.accent,
                          backgroundColor: palette.linePanel,
                          borderRadius: AppDesign.radius,
                          semanticsLabel: label,
                        ),
                      ),
                    ),
                  ],
                  if (action != null) ...[
                    const SizedBox(height: AppDesign.spaceMd),
                    action!,
                  ],
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _frame(Widget child) => framed
      ? ConsolePanel(
          padding: const EdgeInsets.all(AppDesign.spaceXl),
          child: child,
        )
      : child;
}
