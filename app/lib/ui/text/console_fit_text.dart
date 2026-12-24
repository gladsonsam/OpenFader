import 'dart:math' as math;

import 'package:flutter/widgets.dart';

import '../../design.dart';

/// Whether the reader's text is so large that a phone needs shorter lines.
bool consoleLargeText(BuildContext context) =>
    MediaQuery.textScalerOf(context).scale(10) > 12;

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
double consoleTextWidth(BuildContext context, String text, TextStyle style) =>
    _measure(
      text,
      DefaultTextStyle.of(context).style.merge(style),
      MediaQuery.textScalerOf(context),
      1,
      double.infinity,
    ).size.width;

/// The height of [text] on at most [lines] lines of [width], at the reader's
/// text size. Null where it does not fit. A word is never broken over two lines.
double? consoleTextHeight(
  BuildContext context,
  String text,
  TextStyle style,
  double width, {
  int lines = 1,
}) {
  final found = _measure(
    text,
    DefaultTextStyle.of(context).style.merge(style),
    MediaQuery.textScalerOf(context),
    lines,
    math.max(0, width),
  );
  return !found.cut && found.word <= width ? found.size.height : null;
}

bool _fits(
  String text,
  TextStyle style,
  TextScaler scaler,
  BoxConstraints room, [
  int lines = 1,
]) {
  final found = _measure(
    text,
    style,
    scaler,
    lines,
    lines == 1 ? double.infinity : room.maxWidth,
  );
  return lines == 1
      ? found.size.width <= room.maxWidth
      // A word is never broken over two lines.
      : !found.cut &&
            found.word <= room.maxWidth &&
            found.size.height <= room.maxHeight;
}

/// The size of a text, the width of its longest word, and whether it needs
/// more lines than it may have.
typedef _Measured = ({Size size, double word, bool cut});

final _measured = <(String, TextStyle, TextScaler, int, double), _Measured>{};
bool _followsFonts = false;

/// Names and labels stay the same while a page is built again for a new
/// selection, so each of them is laid out only once.
_Measured _measure(
  String text,
  TextStyle style,
  TextScaler scaler,
  int lines,
  double width,
) {
  if (!_followsFonts) {
    _followsFonts = true;
    PaintingBinding.instance.systemFonts.addListener(_measured.clear);
  }
  final key = (text, style, scaler, lines, width);
  final known = _measured[key];
  if (known != null) return known;
  final painter = TextPainter(
    text: TextSpan(text: text, style: style),
    textDirection: TextDirection.ltr,
    textScaler: scaler,
    maxLines: lines,
  )..layout(maxWidth: width);
  final found = (
    size: painter.size,
    word: painter.minIntrinsicWidth,
    cut: painter.didExceedMaxLines,
  );
  painter.dispose();
  if (_measured.length >= 4000) _measured.clear();
  return _measured[key] = found;
}

/// With larger text a line may go down to what [size] is at the normal text
/// size. That is easier to read than half a word.
double _smallest(double size, TextScaler scaler) {
  final scaled = scaler.scale(size);
  return scaled > size ? size * size / scaled : size;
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
    final least = _smallest(leastSize, MediaQuery.textScalerOf(context));
    return _sizes[(most, room, MediaQuery.textScalerOf(context))] ??= () {
      double width(String name, double size) =>
          consoleTextWidth(context, name, style.copyWith(fontSize: size));
      var size = most;
      for (final name in names) {
        if (width(name, size) <= room || width(name, least) > room) {
          continue;
        }
        while (size > least && width(name, size) > room) {
          size = math.max(least, size - .5);
        }
      }
      return size;
    }();
  }
}

/// One line in the size that it shares with its neighbours.
class ConsoleSharedText extends StatelessWidget {
  final String text;
  final ConsoleSharedFit fit;
  const ConsoleSharedText(this.text, this.fit, {super.key});

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, room) {
      final style = DefaultTextStyle.of(context).style;
      return Text(
        text,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: style.copyWith(
          fontSize: fit.size(context, style, room.maxWidth),
        ),
      );
    },
  );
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
      if (wrap && forms.last.contains(' ')) {
        // Two lines that end in dots say more than one.
        final words = forms.last.split(' ')
          ..sort((a, b) => a.length.compareTo(b.length));
        for (var at = leastSize; at >= AppDesign.microText; at--) {
          final style = sized(at, 2);
          if (_fits(words.last, style, scaler, room) &&
              _fits('A\nA', style, scaler, room, 2)) {
            return text(forms.last, at, 2);
          }
        }
      }
      final smallest = _smallest(leastSize, scaler);
      var at = size < leastSize ? size : leastSize;
      while (at > smallest &&
          !_fits(forms.last, sized(at, 1), scaler, room, 1)) {
        at = math.max(smallest, at - .5);
      }
      return text(forms.last, at);
    },
  );
}
