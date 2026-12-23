import 'package:flutter/widgets.dart';

import '../../design.dart';
import '../../ui/text/console_fit_text.dart';
import '../../ui/text/console_text.dart';

/// How large the words of a button are, from the shared text roles.
enum ButtonSize {
  normal(ConsoleTextRole.body, ConsoleTextRole.minor, AppDesign.spaceLg),
  medium(
    ConsoleTextRole.controlLabel,
    ConsoleTextRole.caption,
    AppDesign.iconSize,
  ),
  large(
    ConsoleTextRole.dialogTitle,
    ConsoleTextRole.smallLabel,
    AppDesign.spaceXl,
  ),
  largest(
    ConsoleTextRole.pageTitle,
    ConsoleTextRole.controlLabel,
    AppDesign.space2xl,
  );

  final ConsoleTextRole _name, _line;
  final double icon;
  const ButtonSize(this._name, this._line, this.icon);

  /// The name, over one line or two.
  TextStyle get name => AppDesign.type(
    _name.size,
    weight: FontWeight.w600,
    height: AppDesign.textHeight,
  );

  /// The line beside the name: what the button does, or its state.
  TextStyle get line => AppDesign.type(_line.size, weight: FontWeight.w500);
}

/// What has to fit on a button. Without [picture] it only has one where there
/// is room.
typedef ButtonWords = ({String name, String? line, bool picture});

typedef FoundFit = ({ButtonSize size, bool icon});

/// One size for all buttons of a page that are equally large, so that a page
/// looks calm. It is the largest one at which every name fits on two lines.
class ButtonFit {
  final List<ButtonWords> words;
  final _found = <(int, int, TextScaler), FoundFit?>{};
  ButtonFit(this.words);

  static bool _fits(
    BuildContext context,
    ButtonWords words,
    ButtonSize size,
    bool icon,
    Size room,
  ) {
    final name = consoleTextHeight(
      context,
      words.name,
      size.name,
      room.width,
      lines: 2,
    );
    if (name == null) return false;
    var height = name;
    if (words.line case final line?) {
      final under = consoleTextHeight(context, line, size.line, room.width);
      if (under == null) return false;
      height += under;
    }
    if (icon || words.picture) height += size.icon + AppDesign.spaceXs;
    return height <= room.height;
  }

  /// Null where [room] is too small for any of them.
  FoundFit? of(BuildContext context, Size room) => _found.putIfAbsent(
    (room.width.round(), room.height.round(), MediaQuery.textScalerOf(context)),
    () {
      // A name that is cut off in every size does not make the others smaller.
      final able = [
        for (final one in words)
          if (_fits(context, one, ButtonSize.normal, false, room)) one,
      ];
      if (able.isEmpty) return null;
      for (final size in ButtonSize.values.reversed) {
        for (final icon in const [true, false]) {
          if (able.every((one) => _fits(context, one, size, icon, room))) {
            return (size: size, icon: icon);
          }
        }
      }
      return null;
    },
  );
}

/// The picture and the words in the middle of a button that is larger than a
/// new one.
class ButtonFace extends StatelessWidget {
  final ButtonFit fit;

  /// Of the button. Its width is what the parent gives.
  final double height;

  /// The last of each is the shortest. An earlier one is taken where it fits
  /// on one line.
  final List<String> names, lines;
  final Widget Function(ButtonSize size) picture;

  /// The picture says something the words do not.
  final bool pictured;

  /// The name comes before the line.
  final bool nameFirst;
  final Color? color;

  /// In place of all this where there is no room for it.
  final Widget small;
  const ButtonFace({
    super.key,
    required this.fit,
    required this.height,
    required this.names,
    this.lines = const [],
    required this.picture,
    this.pictured = false,
    this.nameFirst = false,
    this.color,
    required this.small,
  });

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final room = Size(box.maxWidth, height - AppDesign.spaceSm * 2);
      final found = fit.of(context, room);
      if (found == null) return small;
      final size = found.size, shows = found.icon || pictured;
      var left = room.height;
      if (shows) left -= size.icon + AppDesign.spaceXs;
      if (lines.isNotEmpty) {
        left -= consoleTextHeight(context, '', size.line, room.width) ?? left;
      }
      final least = consoleTextHeight(
        context,
        '',
        ButtonSize.normal.name,
        room.width,
      );
      if (least == null || left < least) return small;
      final line = lines.isEmpty
          ? null
          : ConsoleFitText(
              lines,
              leastSize: size.line.fontSize!,
              style: size.line.copyWith(color: color),
            );
      final name = _name(context, size, Size(room.width, left));
      return Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          if (shows) ...[
            SizedBox(height: size.icon, child: picture(size)),
            const SizedBox(height: AppDesign.spaceXs),
          ],
          if (nameFirst) ...[name, ?line] else ...[?line, name],
        ],
      );
    },
  );

  Widget _name(BuildContext context, ButtonSize size, Size room) {
    Text text(String name, ButtonSize size, int lines) => Text(
      name,
      maxLines: lines,
      softWrap: lines > 1,
      overflow: TextOverflow.ellipsis,
      textAlign: TextAlign.center,
      style: size.name.copyWith(color: color),
    );
    for (final name in names) {
      if (consoleTextFits(context, name, size.name, room.width)) {
        return text(name, size, 1);
      }
    }
    final name = names.last;
    // Some names change while the page is open, such as that of the next
    // scene. They get smaller here, and the other buttons stay as they are.
    for (var at = size.index; at >= 0; at--) {
      final least = ButtonSize.values[at];
      final height = consoleTextHeight(
        context,
        name,
        least.name,
        room.width,
        lines: 2,
      );
      if (height != null && height <= room.height) return text(name, least, 2);
    }
    // Two lines that end in dots say more than one, if no word is broken.
    const least = ButtonSize.normal;
    final line = consoleTextHeight(context, '', least.name, room.width) ?? 0;
    final whole = name
        .split(' ')
        .every(
          (word) => consoleTextFits(context, word, least.name, room.width),
        );
    return text(name, least, whole && line * 2 <= room.height ? 2 : 1);
  }
}
