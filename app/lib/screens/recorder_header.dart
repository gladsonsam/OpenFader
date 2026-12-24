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

/// A timecode. It keeps a fixed height and scales its digits down instead of
/// overflowing a narrow header.
class RecorderClockWell extends StatelessWidget {
  const RecorderClockWell({
    super.key,
    required this.text,
    this.hero = false,
    this.danger = false,
    this.dim = false,
  });
  final String text;
  final bool hero, danger, dim;

  static bool shortWindow(BuildContext context) =>
      MediaQuery.sizeOf(context).height < _shortWindowHeight;

  /// Painted height for the current density.
  static double heightOf(BuildContext context, bool hero) => !hero
      ? ConsoleKeySize.regular.height
      : shortWindow(context)
      ? _clockHeroHeightShort
      : ConsoleDensity.of(context).largeTargets
      ? _clockHeroHeight
      : _clockHeroHeightCompact;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final color = danger
        ? p.readable(p.meterRed)
        : dim
        ? p.textSubtle
        : p.text;
    return Semantics(
      label: 'Time $text',
      excludeSemantics: true,
      child: Container(
        height: heightOf(context, hero),
        padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
        alignment: Alignment.center,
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
                  : shortWindow(context)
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

  /// Of a row with the two lines and keys beside them.
  static double heightOf(BuildContext context) => math.max(
    AppDesign.touchTarget,
    (MediaQuery.textScalerOf(context).scale(
              ConsoleTextRole.sectionTitle.size + ConsoleTextRole.caption.size,
            ) *
            1.25)
        .ceilToDouble(),
  );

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

/// A key of the recorder that can be chosen or on. A line around it shows
/// that, so it does not look like the key that records.
class RecorderKey extends StatelessWidget {
  const RecorderKey({
    super.key,
    required this.label,
    this.semanticLabel,
    this.selected,
    this.icon,
    this.iconOnly = false,
    this.expand = false,
    this.width,
    required this.onPressed,
    this.unavailableReason,
  });
  final String label;
  final String? semanticLabel;

  /// Null for a key that only does something.
  final bool? selected;
  final IconData? icon;

  /// Where large text leaves no room for the word.
  final bool iconOnly;
  final bool expand;
  final double? width;
  final VoidCallback? onPressed;
  final String? unavailableReason;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final key = ConsoleKey(
      label: label,
      semanticLabel: semanticLabel,
      icon: iconOnly ? null : icon,
      glyph: iconOnly ? Icon(icon, size: AppDesign.iconSize) : null,
      height: AppDesign.touchTarget,
      horizontalPadding: AppDesign.spaceSm,
      expand: expand,
      width: width,
      onPressed: onPressed,
      unavailableReason: unavailableReason,
    );
    if (selected == null) return key;
    return MergeSemantics(
      child: Semantics(
        selected: selected,
        child: DecoratedBox(
          position: DecorationPosition.foreground,
          decoration: BoxDecoration(
            borderRadius: AppDesign.actionCorners,
            border: selected!
                ? Border.all(color: p.selectedLine, width: p.selectedWidth)
                : null,
          ),
          child: key,
        ),
      ),
    );
  }
}

/// The keys of the page and the surfaces above the tracks.
class RecorderHeader extends StatelessWidget {
  const RecorderHeader({super.key, required this.children});
  final List<Widget> children;

  @override
  Widget build(BuildContext context) => ConsoleFocusArea(
    place: ConsoleAreaPlace.bar,
    child: Padding(
      padding: const EdgeInsets.fromLTRB(
        AppDesign.spaceMd,
        AppDesign.spaceMd,
        AppDesign.spaceMd,
        0,
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: AppDesign.spaceMd,
        children: children,
      ),
    ),
  );
}

/// One surface of the recorder with the usual space around what is in it.
class RecorderSurface extends StatelessWidget {
  const RecorderSurface({super.key, required this.child});
  final Widget child;

  @override
  Widget build(BuildContext context) => ConsoleSections(
    clip: false,
    children: [Padding(padding: AppDesign.panelPadding, child: child)],
  );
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

/// How far a level is, as a bar in a groove. As wide as its place.
class RecorderLevelBar extends StatelessWidget {
  const RecorderLevelBar({
    super.key,
    required this.height,
    required this.on,
    required this.fraction,
    required this.color,
  });
  final double height, fraction;

  /// The colour of the surface that the groove is in.
  final Color on;
  final Color color;

  static const _corners = BorderRadius.all(Radius.circular(2));

  @override
  Widget build(BuildContext context) => RepaintBoundary(
    child: Container(
      height: height,
      decoration: BoxDecoration(
        color: ConsolePalette.of(context).groove(on),
        borderRadius: _corners,
      ),
      alignment: Alignment.centerLeft,
      child: FractionallySizedBox(
        widthFactor: fraction,
        heightFactor: 1,
        child: DecoratedBox(
          decoration: BoxDecoration(color: color, borderRadius: _corners),
        ),
      ),
    ),
  );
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
        ? p.display.amber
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
        SizedBox(
          width: 64,
          child: RecorderLevelBar(
            height: 6,
            on: p.panel,
            fraction: fraction,
            color: color,
          ),
        ),
      ],
    );
  }
}

/// Text that says what to do when it is tapped. Only text without [help].
class RecorderHelpTap extends StatelessWidget {
  const RecorderHelpTap({super.key, required this.help, required this.child});
  final String? help;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final help = this.help;
    if (help == null) return child;
    void say() => showConsoleNotice(context, ConsoleNotice(help));
    return MergeSemantics(
      child: Semantics(
        button: true,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: say,
          child: child,
        ),
      ),
    );
  }
}

/// The audio interface that is used, and what listens to it.
class RecorderInterface extends StatelessWidget {
  const RecorderInterface({
    super.key,
    required this.device,
    required this.note,
    this.noteHelp,
    required this.gone,
    this.format,
    this.onDevice,
    this.monitor,
    this.onMonitor,
    this.oneLine = false,
  });

  /// Under the name, where a phone usually keeps room for two.
  final bool oneLine;

  /// Null while none is chosen.
  final String? device;

  /// Its channels and rate.
  final String? format;

  /// Opens the page to choose one.
  final VoidCallback? onDevice;

  /// Instead of the name while there is something to know.
  final String? note;

  /// What a tap on [note] says, or null.
  final String? noteHelp;

  /// Why the keys cannot be used while they have nothing to open.
  final String gone;

  /// Input monitor state; null hides the monitor group.
  final RecorderMonitorSummary? monitor;
  final VoidCallback? onMonitor;

  /// The two keys, also for a page without room for this surface.
  static List<Widget> keys({
    required bool chosen,
    required String gone,
    required VoidCallback? onDevice,
    required RecorderMonitorSummary? monitor,
    required VoidCallback? onMonitor,
    bool named = false,
  }) => [
    RecorderKey(
      label: named
          ? 'Interface'
          : chosen
          ? 'Change'
          : 'Choose',
      semanticLabel: chosen
          ? 'Change audio interface'
          : 'Choose audio interface',
      onPressed: onDevice,
      unavailableReason: gone,
    ),
    if (monitor != null)
      RecorderKey(
        label: 'Monitor',
        semanticLabel: monitor.active ? 'Input monitor, on' : 'Input monitor',
        selected: monitor.active,
        onPressed: onMonitor,
        unavailableReason: gone,
      ),
  ];

  @override
  Widget build(BuildContext context) {
    final narrow = MediaQuery.sizeOf(context).width < AppDesign.phoneBreakpoint;
    final m = monitor;
    final text = note ?? [device ?? 'None chosen', ?format].join(', ');
    return RecorderSurface(
      child: Row(
        spacing: AppDesign.spaceSm,
        children: [
          Expanded(
            child: RecorderHelpTap(
              help: noteHelp,
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  ConsoleFitText(
                    const ['Audio interface', 'Interface'],
                    textAlign: TextAlign.start,
                    leastSize: AppDesign.controlLabel,
                    style: consoleTextStyle(
                      context,
                      ConsoleTextRole.sectionTitle,
                    ),
                  ),
                  Tooltip(
                    message: text,
                    child: Stack(
                      children: [
                        // Keeps the height of the surface, whatever it says.
                        if (narrow && !oneLine)
                          const ExcludeSemantics(
                            child: ConsoleText(
                              '\n',
                              role: ConsoleTextRole.caption,
                            ),
                          ),
                        ConsoleText(
                          text,
                          role: ConsoleTextRole.caption,
                          tone: ConsoleTextTone.muted,
                          maxLines: narrow && !oneLine ? 2 : 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
          if (m != null && m.active && (!narrow || m.drops > 0))
            _monitorGroup(context, m),
          ...keys(
            chosen: device != null,
            gone: gone,
            onDevice: onDevice,
            monitor: m,
            onMonitor: onMonitor,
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
        if (wide) ...[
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
          if (m.drops > 0) const SizedBox(width: AppDesign.spaceSm),
        ],
        if (m.drops > 0)
          Tooltip(
            message: 'Gaps in the monitor sound',
            child: ConsoleText(
              'Monitor dropouts ${m.drops}',
              role: ConsoleTextRole.caption,
              tone: ConsoleTextTone.warning,
              maxLines: 1,
            ),
          ),
      ],
    );
  }
}
