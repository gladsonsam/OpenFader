import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';

/// Digit sizes of the timecode well. Recording shows one large counter;
/// playback keeps a slim one beside the transport keys.
const double _clockHeroSize = 64;
const double _clockSlimSize = 30;
const double _clockHeroHeight = 76;
const double _clockHeroHeightCompact = 64;

/// Below this window height the hero well gives height back to the tiles.
const double _shortWindowHeight = 720;
const double _clockHeroSizeShort = 44;
const double _clockHeroHeightShort = 52;
const String _condensed = 'Barlow Condensed';

/// Width above which the header is one row (Record view needs about 1.2k).
const double _singleRowWidth = 1180;

/// Recessed readout holding a timecode. The well keeps a fixed height and
/// scales its digits down instead of overflowing a narrow header.
class RecorderClockWell extends StatelessWidget {
  const RecorderClockWell({
    super.key,
    required this.text,
    this.hero = false,
    this.danger = false,
    this.dim = false,
    this.semanticLabel,
  });
  final String text;
  final bool hero, danger, dim;
  final String? semanticLabel;

  /// Painted height for the current density.
  static bool _short(BuildContext context) =>
      MediaQuery.sizeOf(context).height < _shortWindowHeight;

  static double heightOf(BuildContext context, bool hero) => !hero
      ? ConsoleKeySize.regular.height
      : _short(context)
      ? _clockHeroHeightShort
      : ConsoleDensity.of(context).largeTargets
      ? _clockHeroHeight
      : _clockHeroHeightCompact;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final color = danger
        ? p.meterRed
        : dim
        ? p.textSubtle
        : p.text;
    return Semantics(
      label: semanticLabel ?? 'Time $text',
      excludeSemantics: true,
      child: Container(
        height: heightOf(context, hero),
        padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
        alignment: Alignment.center,
        decoration: BoxDecoration(
          color: p.well,
          border: Border.all(color: p.line),
          borderRadius: AppDesign.actionCorners,
        ),
        child: FittedBox(
          fit: BoxFit.scaleDown,
          child: Text(
            text,
            maxLines: 1,
            style: TextStyle(
              color: color,
              fontFamily: _condensed,
              fontSize: !hero
                  ? _clockSlimSize
                  : _short(context)
                  ? _clockHeroSizeShort
                  : _clockHeroSize,
              fontWeight: FontWeight.w600,
              height: 1,
              fontFeatures: const [FontFeature.tabularFigures()],
            ),
          ),
        ),
      ),
    );
  }
}

/// Two-line label: a title with a muted detail line beneath.
class RecorderTitle extends StatelessWidget {
  const RecorderTitle({super.key, required this.title, this.detail});
  final String title;
  final String? detail;

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      ConsoleText(
        title,
        role: ConsoleTextRole.sectionTitle,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
      ),
      if (detail != null)
        ConsoleText(
          detail!,
          role: ConsoleTextRole.caption,
          tone: ConsoleTextTone.muted,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
    ],
  );
}

/// Single header row. [lead] holds Home and the mode keys, [info] the take
/// name, [clock] the timecode cluster, [actions] the transport keys and [tools]
/// the Tools chip. Below [AppDesign.compactToolbarBreakpoint] the row splits
/// in two so keys keep their size instead of shrinking.
class RecorderHeaderBar extends StatelessWidget {
  const RecorderHeaderBar({
    super.key,
    required this.lead,
    required this.clock,
    required this.actions,
    required this.tools,
    this.info,
  });
  final Widget lead, clock, actions, tools;
  final Widget? info;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return ColoredBox(
      color: p.recorderSurface,
      child: Padding(
        padding: const EdgeInsets.symmetric(
          horizontal: AppDesign.spaceMd,
          vertical: AppDesign.spaceSm,
        ),
        child: LayoutBuilder(
          builder: (context, box) {
            if (box.maxWidth < _singleRowWidth) {
              final tight = box.maxWidth < AppDesign.compactToolbarBreakpoint;
              return Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Row(
                    children: [
                      lead,
                      if (info != null && !tight) ...[
                        const SizedBox(width: AppDesign.spaceLg),
                        Expanded(child: info!),
                      ] else
                        const Spacer(),
                      const SizedBox(width: AppDesign.spaceSm),
                      tools,
                    ],
                  ),
                  if (info != null && tight) info!,
                  const SizedBox(height: AppDesign.spaceXs),
                  if (tight) ...[
                    clock,
                    const SizedBox(height: AppDesign.spaceXs),
                    Align(alignment: Alignment.centerRight, child: actions),
                  ] else
                    Row(
                      children: [
                        Expanded(child: clock),
                        const SizedBox(width: AppDesign.spaceMd),
                        actions,
                      ],
                    ),
                ],
              );
            }
            return Row(
              children: [
                lead,
                if (info != null) ...[
                  const SizedBox(width: AppDesign.spaceLg),
                  ConstrainedBox(
                    constraints: const BoxConstraints(maxWidth: 300),
                    child: info!,
                  ),
                ],
                const SizedBox(width: AppDesign.spaceLg),
                Expanded(
                  child: Align(alignment: Alignment.centerLeft, child: clock),
                ),
                const SizedBox(width: AppDesign.spaceLg),
                actions,
                const SizedBox(width: AppDesign.spaceLg),
                tools,
              ],
            );
          },
        ),
      ),
    );
  }
}

/// Dropouts and device status along the bottom of the recording view.
class RecorderStatusBar extends StatelessWidget {
  const RecorderStatusBar({
    super.key,
    required this.device,
    required this.note,
    required this.dropouts,
  });
  final String device;
  final String? note;
  final int dropouts;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Container(
      constraints: const BoxConstraints(minHeight: AppDesign.touchTarget),
      padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceLg),
      decoration: BoxDecoration(
        color: p.well,
        border: Border.all(color: p.line),
        borderRadius: AppDesign.radius,
      ),
      child: Row(
        children: [
          ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 360),
            child: ConsoleText(
              device,
              role: ConsoleTextRole.body,
              tone: ConsoleTextTone.muted,
              weight: FontWeight.w600,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          const SizedBox(width: AppDesign.spaceLg),
          Expanded(
            child: note == null
                ? const SizedBox.shrink()
                : Tooltip(
                    message: note!,
                    child: ConsoleText(
                      note!,
                      role: ConsoleTextRole.caption,
                      tone: ConsoleTextTone.muted,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
          ),
          const SizedBox(width: AppDesign.spaceLg),
          Semantics(
            label: 'Audio dropouts $dropouts',
            excludeSemantics: true,
            child: ConsoleText(
              dropouts == 0 ? 'Dropouts 0' : 'Dropouts $dropouts',
              role: ConsoleTextRole.body,
              tone: dropouts == 0
                  ? ConsoleTextTone.muted
                  : ConsoleTextTone.warning,
              weight: FontWeight.w600,
            ),
          ),
        ],
      ),
    );
  }
}
