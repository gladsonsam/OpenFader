import 'package:flutter/widgets.dart';

import '../../design.dart';

/// Whether [text] fits [width] on one line, at the reader's text size.
bool consoleTextFits(
  BuildContext context,
  String text,
  TextStyle style,
  double width,
) => _fits(
  text,
  DefaultTextStyle.of(context).style.merge(style),
  MediaQuery.textScalerOf(context),
  BoxConstraints(maxWidth: width),
);

/// The width of [text] on one line, at the reader's text size.
double consoleTextWidth(BuildContext context, String text, TextStyle style) {
  final painter = TextPainter(
    text: TextSpan(
      text: text,
      style: DefaultTextStyle.of(context).style.merge(style),
    ),
    textDirection: TextDirection.ltr,
    textScaler: MediaQuery.textScalerOf(context),
    maxLines: 1,
  )..layout();
  final width = painter.width;
  painter.dispose();
  return width;
}

bool _fits(
  String text,
  TextStyle style,
  TextScaler scaler,
  BoxConstraints room, [
  int lines = 1,
]) {
  final painter = TextPainter(
    text: TextSpan(text: text, style: style),
    textDirection: TextDirection.ltr,
    textScaler: scaler,
    maxLines: lines,
  )..layout(maxWidth: lines == 1 ? double.infinity : room.maxWidth);
  final fits = lines == 1
      ? painter.width <= room.maxWidth
      // A word is never broken over two lines.
      : !painter.didExceedMaxLines &&
            painter.minIntrinsicWidth <= room.maxWidth &&
            painter.height <= room.maxHeight;
  painter.dispose();
  return fits;
}

/// One text size for a row of names, so that neighbours do not differ. It is
/// the largest size at which each of them fits its place on one line. A name
/// that is cut off at [leastSize] too does not make the others smaller.
class ConsoleSharedFit {
  final Set<String> names;
  final double leastSize;
  final _sizes = <(double, double, TextScaler), double>{};
  ConsoleSharedFit(this.names, {this.leastSize = AppDesign.minorText});

  double size(BuildContext context, TextStyle style, double room) {
    final most = style.fontSize ?? AppDesign.body;
    return _sizes[(most, room, MediaQuery.textScalerOf(context))] ??= () {
      double width(String name, double size) =>
          consoleTextWidth(context, name, style.copyWith(fontSize: size));
      var size = most;
      for (final name in names) {
        if (width(name, size) <= room || width(name, leastSize) > room) {
          continue;
        }
        while (size > leastSize && width(name, size) > room) {
          size -= .5;
        }
      }
      return size;
    }();
  }
}

/// A label for a narrow place. It takes the first of [forms] that fits, each a
/// little smaller where that is enough. Only the last one is ever cut off.
class ConsoleFitText extends StatelessWidget {
  final List<String> forms;
  final TextStyle style;
  final double leastSize;

  /// Two lines before the text is cut off, where the height allows it.
  final bool wrap;
  final TextAlign textAlign;
  const ConsoleFitText(
    this.forms, {
    super.key,
    required this.style,
    this.leastSize = AppDesign.minorText,
    this.wrap = false,
    this.textAlign = TextAlign.center,
  });

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, room) {
      final full = DefaultTextStyle.of(context).style.merge(style);
      final scaler = MediaQuery.textScalerOf(context);
      final size = full.fontSize ?? AppDesign.body;
      TextStyle sized(double size, int lines) =>
          full.copyWith(fontSize: size, height: lines == 1 ? null : 1.05);
      Text text(String form, double size, [int lines = 1]) => Text(
        form,
        maxLines: lines,
        softWrap: lines > 1,
        overflow: TextOverflow.ellipsis,
        textAlign: textAlign,
        style: sized(size, lines),
      );
      for (final lines in wrap ? const [1, 2] : const [1]) {
        for (final form in forms) {
          final least = lines == 1 ? leastSize : AppDesign.microText;
          for (var at = size; at >= least; at--) {
            if (_fits(form, sized(at, lines), scaler, room, lines)) {
              return text(form, at, lines);
            }
          }
        }
      }
      return text(forms.last, size < leastSize ? size : leastSize);
    },
  );
}
