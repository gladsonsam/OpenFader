import 'dart:math' as math;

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
            style: AppDesign.text(
              color: color,
              family: _condensed,
              size: !hero
                  ? _clockSlimSize
                  : _short(context)
                  ? _clockHeroSizeShort
                  : _clockHeroSize,
              weight: FontWeight.w600,
              height: 1,
              features: const [FontFeature.tabularFigures()],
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
    this.extraWidth = 0,
  });

  /// What [lead] holds beyond Home and two mode keys.
  final double extraWidth;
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
            if (box.maxWidth < _singleRowWidth + extraWidth) {
              final tight = box.maxWidth < AppDesign.compactToolbarBreakpoint;
              return Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Row(
                    children: [
                      if (box.maxWidth < AppDesign.phoneBreakpoint)
                        Expanded(child: lead)
                      else
                        lead,
                      if (info != null && !tight) ...[
                        const SizedBox(width: AppDesign.spaceLg),
                        Expanded(child: info!),
                      ] else if (box.maxWidth >= AppDesign.phoneBreakpoint)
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

/// Live input monitor summary shown in the status bar. Everything comes from
/// the recorder host's monitor state; nothing here assumes an interface.
class RecorderMonitorSummary {
  const RecorderMonitorSummary({
    required this.active,
    this.output,
    this.peakLeft = 0,
    this.peakRight = 0,
    this.drops = 0,
    this.error,
  });

  /// Reads the host's `monitor` map and `monitor_outputs` list.
  factory RecorderMonitorSummary.fromState(Map state) {
    final monitor = state['monitor'] is Map
        ? state['monitor'] as Map
        : const {};
    final config = monitor['config'] is Map
        ? monitor['config'] as Map
        : const {};
    final id = config['output_device_id'];
    String? output;
    if (state['monitor_outputs'] is List) {
      for (final item in state['monitor_outputs'] as List) {
        if (item is Map && '${item['id']}' == '$id' && item['name'] is String) {
          output = item['name'] as String;
        }
      }
    }
    double peak(dynamic v) => v is num && v.isFinite ? v.toDouble() : 0;
    int count(dynamic v) => v is num && v.isFinite ? v.toInt() : 0;
    final error = monitor['error'];
    return RecorderMonitorSummary(
      active: monitor['active'] == true,
      output: output,
      peakLeft: peak(monitor['peak_left']),
      peakRight: peak(monitor['peak_right']),
      drops:
          count(monitor['dropped_frames']) + count(monitor['underrun_frames']),
      error: error is String && error.trim().isNotEmpty ? error : null,
    );
  }

  final bool active;
  final String? output;
  final double peakLeft, peakRight;
  final int drops;
  final String? error;
}

/// One horizontal level bar on the dBFS law used by the level tiles.
class _MonitorBar extends StatelessWidget {
  const _MonitorBar({required this.label, required this.peak});
  final String label;
  final double peak;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final db = peak <= 0 ? -60.0 : 20 * math.log(peak) / math.ln10;
    final fraction = ((db.clamp(-60.0, 0.0) + 60) / 60).toDouble();
    final color = db >= -6
        ? p.meterRed
        : db >= -18
        ? p.amber
        : p.meter;
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        ConsoleText(
          label,
          role: ConsoleTextRole.caption,
          tone: ConsoleTextTone.muted,
        ),
        const SizedBox(width: AppDesign.spaceXs),
        ClipRRect(
          borderRadius: BorderRadius.circular(2),
          child: Container(
            width: 64,
            height: 6,
            color: p.panel,
            alignment: Alignment.centerLeft,
            child: FractionallySizedBox(
              widthFactor: fraction,
              child: ColoredBox(color: color),
            ),
          ),
        ),
      ],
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
    this.monitor,
    this.onMonitor,
  });
  final String device;
  final String? note;
  final int dropouts;

  /// Input monitor state; null hides the monitor group.
  final RecorderMonitorSummary? monitor;
  final VoidCallback? onMonitor;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final narrow =
        MediaQuery.sizeOf(context).width < AppDesign.phoneBreakpoint;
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
          if (note == null || !narrow) ...[
            Flexible(
              fit: narrow ? FlexFit.tight : FlexFit.loose,
              child: ConstrainedBox(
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
            ),
            const SizedBox(width: AppDesign.spaceLg),
          ],
          Expanded(
            flex: narrow && note == null ? 0 : 1,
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
          if (monitor case final m?) ...[
            const SizedBox(width: AppDesign.spaceMd),
            _monitorGroup(context, m),
          ],
          const SizedBox(width: AppDesign.spaceLg),
          Semantics(
            label: 'Audio dropouts $dropouts',
            excludeSemantics: true,
            child: ConsoleText(
              'Dropouts $dropouts',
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

  Widget _monitorGroup(BuildContext context, RecorderMonitorSummary m) {
    final wide = MediaQuery.sizeOf(context).width >= AppDesign.phoneBreakpoint;
    final output = m.output;
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (m.active && wide) ...[
          if (output != null)
            ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 140),
              child: Tooltip(
                message: 'Monitor output, $output',
                child: ConsoleText(
                  output,
                  role: ConsoleTextRole.caption,
                  tone: ConsoleTextTone.muted,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ),
          const SizedBox(width: AppDesign.spaceSm),
          Semantics(
            label: 'Monitor level left and right',
            excludeSemantics: true,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.end,
              children: [
                _MonitorBar(label: 'L', peak: m.peakLeft),
                const SizedBox(height: AppDesign.spaceXs),
                _MonitorBar(label: 'R', peak: m.peakRight),
              ],
            ),
          ),
          const SizedBox(width: AppDesign.spaceSm),
        ],
        if (m.active && m.drops > 0) ...[
          Tooltip(
            message: 'Monitor dropped or underrun frames',
            child: ConsoleText(
              'Monitor drops ${m.drops}',
              role: ConsoleTextRole.caption,
              tone: ConsoleTextTone.warning,
              maxLines: 1,
            ),
          ),
          const SizedBox(width: AppDesign.spaceSm),
        ],
        ConsoleKey(
          label: 'Monitor',
          size: ConsoleKeySize.compact,
          toggle: true,
          on: m.active,
          onPressed: onMonitor,
          unavailableReason: 'Input monitoring is unavailable.',
        ),
      ],
    );
  }
}
