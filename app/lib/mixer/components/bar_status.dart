import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import '../design.dart';

/// What the bar says while the page under it is not live.
@immutable
class BarStatus {
  /// Of the mixer.
  final String name;

  /// What is wrong, in a few words. Empty while all goes well.
  final String trouble;

  /// More about it, for who asks.
  final String detail;
  final VoidCallback? onRetry;

  /// To the list of mixers. Null for someone who has no other mixer.
  final VoidCallback? onLeave;

  const BarStatus({
    required this.name,
    this.trouble = '',
    this.detail = '',
    this.onRetry,
    this.onLeave,
  });

  bool get troubled => trouble.isNotEmpty;

  @override
  bool operator ==(Object other) =>
      other is BarStatus &&
      name == other.name &&
      trouble == other.trouble &&
      detail == other.detail &&
      onRetry == other.onRetry &&
      onLeave == other.onLeave;
  @override
  int get hashCode => Object.hash(name, trouble, detail, onRetry, onLeave);
}

/// The status and, apart from it, how far the mixer has been read: that
/// changes many times a second and only moves a line.
class BarStatusSource {
  BarStatusSource([BarStatus? status]) : at = ValueNotifier(status);

  /// Null once the page is live.
  final ValueNotifier<BarStatus?> at;
  final progress = ValueNotifier(0.0);

  /// Longer than this is no longer a moment, and the bar says why.
  static const patience = Duration(seconds: 3);
  final _since = Stopwatch()..start();
  bool get slow => _since.elapsed > patience;

  /// A new attempt, or the mixer is back and only has to be read.
  void again({bool fromStart = false}) {
    _since.reset();
    if (fromStart) progress.value = 0;
  }

  /// The line never goes back.
  void advance(double part) {
    if (part > progress.value) progress.value = part.clamp(0, 1);
  }

  void dispose() {
    at.dispose();
    progress.dispose();
  }
}

/// A thin line that runs once along the lower edge of the bar.
class BarProgressLine extends StatelessWidget {
  static const height = AppDesign.spaceXs / 2;
  final ValueListenable<double> progress;
  const BarProgressLine(this.progress, {super.key});

  @override
  Widget build(BuildContext context) => IgnorePointer(
    child: RepaintBoundary(
      child: CustomPaint(
        size: const Size.fromHeight(height),
        painter: _LinePainter(progress, ConsolePalette.of(context).accent),
      ),
    ),
  );
}

class _LinePainter extends CustomPainter {
  final ValueListenable<double> progress;
  final Color color;
  _LinePainter(this.progress, this.color) : super(repaint: progress);

  @override
  void paint(Canvas canvas, Size size) => canvas.drawRect(
    Offset.zero & Size(size.width * progress.value, size.height),
    Paint()..color = color,
  );

  @override
  bool shouldRepaint(_LinePainter old) =>
      old.progress != progress || old.color != color;
}

/// In the place of the value in use.
class BarConnecting extends StatelessWidget {
  const BarConnecting({super.key});

  @override
  Widget build(BuildContext context) => FittedBox(
    fit: BoxFit.scaleDown,
    child: Text(
      'Connecting',
      maxLines: 1,
      style: mixerType(
        context,
        AppDesign.body,
        weight: FontWeight.w600,
        color: ConsolePalette.of(context).mutedText,
      ),
    ),
  );
}

/// What went wrong. Tapping it tells more.
class BarTrouble extends StatelessWidget {
  final BarStatus status;
  final TextAlign align;
  const BarTrouble(this.status, {super.key, this.align = TextAlign.start});

  @override
  Widget build(BuildContext context) {
    final detail = status.detail;
    final more = detail.isEmpty || detail == status.trouble
        ? null
        : () => showConsoleChoice<bool>(
            context,
            title: status.trouble,
            message: detail,
            actions: const [
              ConsoleDialogAction(
                label: 'Close',
                value: false,
                variant: ConsoleButtonVariant.quiet,
              ),
            ],
          );
    return Semantics(
      liveRegion: true,
      button: more != null,
      label: more == null ? status.trouble : '${status.trouble}. $detail',
      excludeSemantics: true,
      onTap: more,
      child: InkWell(
        onTap: more,
        child: SizedBox.expand(
          child: Align(
            alignment: align == TextAlign.center
                ? Alignment.center
                : Alignment.centerLeft,
            child: ConsoleFitText(
              [status.trouble],
              wrap: true,
              textAlign: align,
              style: mixerType(
                context,
                AppDesign.body,
                weight: FontWeight.w600,
                color: ConsolePalette.of(context).amber,
              ),
            ),
          ),
        ),
      ),
    );
  }

  /// The two ways on, as tall as the words beside them.
  static List<Widget> keys(BarStatus status, {bool expand = false}) => [
    if (status.onLeave case final leave?)
      ConsoleKey(
        label: 'Connections',
        height: AppDesign.touchTarget,
        horizontalPadding: AppDesign.spaceSm,
        expand: expand,
        onPressed: leave,
      ),
    if (status.onRetry case final retry?)
      ConsoleKey(
        label: 'Try again',
        height: AppDesign.touchTarget,
        horizontalPadding: AppDesign.spaceSm,
        expand: expand,
        on: true,
        onPressed: retry,
      ),
  ];
}
