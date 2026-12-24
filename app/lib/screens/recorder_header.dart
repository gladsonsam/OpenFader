import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../mixer/components/toolbar.dart' show MixerBarFrame;
import '../ui/console.dart';
import 'recorder_arrangement.dart' show RecorderArrangement;

const String _condensed = 'Barlow Condensed';

/// The time in the bar. It keeps its width, whatever it shows.
class RecorderClockWell extends StatelessWidget {
  const RecorderClockWell({
    super.key,
    required this.text,
    this.danger = false,
    this.dim = false,
  });
  final String text;
  final bool danger, dim;

  static const _digits = 30.0;
  static const width = 92.0;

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
      child: SizedBox(
        width: width,
        child: FittedBox(
          fit: BoxFit.scaleDown,
          child: Text(
            text,
            maxLines: 1,
            style: AppDesign.text(
              color: color,
              family: _condensed,
              size: _digits,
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
  const RecorderTitle({
    super.key,
    required this.title,
    this.detail,
    this.warning = false,
    this.dim = false,
  });
  final String title;
  final String? detail;

  /// Of what [detail] says.
  final bool warning;

  /// For what cannot be used now.
  final bool dim;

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
        tone: dim ? ConsoleTextTone.muted : ConsoleTextTone.normal,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
      ),
      if (detail != null)
        ConsoleText(
          detail!,
          role: ConsoleTextRole.caption,
          tone: warning ? ConsoleTextTone.warning : ConsoleTextTone.muted,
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

/// Recording or playback, side by side in one frame.
class RecorderModes extends StatelessWidget {
  const RecorderModes({super.key, required this.children});
  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Container(
      height: AppDesign.touchTarget,
      clipBehavior: Clip.antiAlias,
      decoration: BoxDecoration(color: p.panel, borderRadius: AppDesign.radius),
      foregroundDecoration: BoxDecoration(
        borderRadius: AppDesign.radius,
        border: Border.all(color: p.line),
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [for (final child in children) Expanded(child: child)],
      ),
    );
  }
}

/// The take in the bar, where a tap chooses another one.
class RecorderFieldKey extends StatelessWidget {
  const RecorderFieldKey({
    super.key,
    required this.label,
    required this.onPressed,
    this.unavailableReason,
    this.onMenu,
    required this.child,
  });
  final String label;
  final VoidCallback? onPressed;
  final String? unavailableReason;

  /// After a secondary click or a hold, at that place of the window.
  final void Function(BuildContext anchor, Offset at)? onMenu;
  final Widget child;

  @override
  Widget build(BuildContext context) => ConsoleReason(
    reason: onPressed == null ? unavailableReason : null,
    builder: (context, say) {
      final tap = onPressed ?? say;
      return Semantics(
        button: true,
        enabled: onPressed != null,
        label: label,
        excludeSemantics: true,
        onTap: tap,
        child: ConsoleFocus(
          onTap: tap,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: tap,
            onSecondaryTapUp: onMenu == null
                ? null
                : (d) => onMenu!(context, d.globalPosition),
            onLongPressStart: onMenu == null
                ? null
                : (d) => onMenu!(context, d.globalPosition),
            child: SizedBox(height: RecorderHeader.fieldHeight, child: child),
          ),
        ),
      );
    },
  );
}

class RecorderMode extends StatelessWidget {
  const RecorderMode({
    super.key,
    required this.label,
    required this.selected,
    required this.onPressed,
    this.unavailableReason,
  });
  final String label;
  final bool selected;
  final VoidCallback? onPressed;
  final String? unavailableReason;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return MergeSemantics(
      child: Semantics(
        selected: selected,
        child: ConsoleKey(
          label: label,
          section: true,
          on: selected,
          outlined: !p.contrast,
          foreground: !selected
              ? p.mutedText
              : p.contrast
              ? p.onAccent
              : p.text,
          height: AppDesign.touchTarget,
          horizontalPadding: AppDesign.spaceXs,
          onPressed: onPressed,
          unavailableReason: unavailableReason,
        ),
      ),
    );
  }
}

/// The bar of the page: as on every page the logo, a field and keys. In the
/// field are the time and the take.
class RecorderHeader extends StatelessWidget {
  const RecorderHeader({
    super.key,
    required this.onMixer,
    required this.clock,
    required this.title,
    this.leastTitle = 0,
    this.device,
    required this.keys,
    this.under = const [],
  });
  final VoidCallback onMixer;
  final Widget clock;

  /// Beside the time. Without [words] there is no room for a few letters.
  final Widget Function({required bool words}) title;

  /// The room that [title] always gets. The time gets smaller for it.
  final double leastTitle;

  /// At the end of the field.
  final Widget? device;
  final List<Widget> keys;

  /// A second row, where one has no room for all.
  final List<Widget> under;

  /// Inside the lines of the field.
  static const fieldHeight = AppDesign.touchTarget - 2;

  /// The field does not grow, so its two lines hardly do.
  static const _largestText = 1.15;

  static const _leastWords = AppDesign.touchTarget * 2;

  @override
  Widget build(BuildContext context) {
    final page = MediaQuery.sizeOf(context).width;
    final compact = page < AppDesign.compactToolbarBreakpoint;
    // The take begins above the start of the tracks, where there is room.
    final start =
        AppDesign.spaceMd +
        RecorderArrangement.labelWidth(page - 2 * AppDesign.spaceMd) +
        AppDesign.spaceXs;
    final time = math.max(
      RecorderClockWell.width + AppDesign.spaceMd,
      start - MixerBarFrame.readoutLeft(compact: compact),
    );
    return ConsoleFocusArea(
      place: ConsoleAreaPlace.bar,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          MixerBarFrame(
            compact: compact,
            onHome: onMixer,
            homeLabel: 'Mixer',
            homeStays: true,
            readout: MediaQuery.withClampedTextScaling(
              maxScaleFactor: _largestText,
              child: LayoutBuilder(
                builder: (context, box) {
                  final width = math.min(
                    time,
                    math.max(0.0, box.maxWidth - leastTitle),
                  );
                  return Row(
                    children: [
                      SizedBox(
                        width: width,
                        child: Align(
                          alignment: Alignment.centerLeft,
                          child: clock,
                        ),
                      ),
                      Expanded(
                        child: title(
                          words: box.maxWidth - width >= _leastWords,
                        ),
                      ),
                      if (device case final device?) ...[
                        const SizedBox(width: AppDesign.spaceSm),
                        device,
                      ],
                    ],
                  );
                },
              ),
            ),
            actions: keys,
          ),
          if (under.isNotEmpty)
            Padding(
              padding: const EdgeInsets.fromLTRB(
                AppDesign.spaceMd,
                AppDesign.spaceSm,
                AppDesign.spaceMd,
                0,
              ),
              child: Row(spacing: AppDesign.spaceSm, children: under),
            ),
        ],
      ),
    );
  }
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

/// What listens to the inputs: where to, how loud, and what got lost.
class RecorderMonitorRow extends StatelessWidget {
  const RecorderMonitorRow({
    super.key,
    required this.monitor,
    required this.onPressed,
  });
  final RecorderMonitorSummary monitor;
  final VoidCallback? onPressed;

  @override
  Widget build(BuildContext context) {
    final m = monitor;
    final wide = MediaQuery.sizeOf(context).width >= AppDesign.phoneBreakpoint;
    return ConsoleLinkRow(
      label: 'Input monitor',
      value: !m.active
          ? 'Off'
          : m.drops > 0
          ? 'Dropouts ${m.drops}'
          : m.output ?? 'On',
      onPressed: onPressed == null ? null : (_) => onPressed!(),
      end: !m.active || !wide
          ? null
          : Semantics(
              label: 'Monitor level left and right',
              excludeSemantics: true,
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.end,
                spacing: AppDesign.spaceXs,
                children: [
                  _MonitorBar(label: 'L', peak: m.peakLeft),
                  _MonitorBar(label: 'R', peak: m.peakRight),
                ],
              ),
            ),
    );
  }
}
