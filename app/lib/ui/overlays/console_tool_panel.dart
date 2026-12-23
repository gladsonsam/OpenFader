import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../layout/console_group.dart';
import 'console_dialogs.dart';

/// A dialog for one tool: its title, then surfaces with a gap between them,
/// and its named keys at the bottom. A surface that holds a long list is
/// [Flexible], or [Expanded] where the panel has a [height].
class ConsoleToolPanel extends StatelessWidget {
  final String title;

  /// In place of the plain title.
  final Widget? header;

  /// A key before the title, such as one that goes back.
  final Widget? leading;

  /// The last key of the title. Closes the panel when null.
  final Widget? end;
  final double endAir;
  final bool busy;
  final double maxWidth;

  /// Kept while the content changes. Null for as high as the content.
  final double? height;

  /// Below this the panel scrolls.
  final double leastHeight;
  final List<Widget> children;

  /// What can be done now, equally wide.
  final List<Widget> keys;
  const ConsoleToolPanel({
    super.key,
    required this.title,
    this.header,
    this.leading,
    this.end,
    this.endAir = AppDesign.keyAir,
    this.busy = false,
    this.maxWidth = AppDesign.dialogMaxWidth,
    this.height,
    this.leastHeight = AppDesign.touchTarget * 6,
    this.children = const [],
    this.keys = const [],
  });

  @override
  Widget build(BuildContext context) => ConsolePanelFrame(
    title: title,
    maxWidth: maxWidth,
    height: height,
    leastHeight: leastHeight,
    child: ConsoleToolPanelBody(
      title: title,
      header: header,
      leading: leading,
      end: end,
      endAir: endAir,
      busy: busy,
      keys: keys,
      children: children,
    ),
  );
}

/// What a [ConsoleToolPanel] holds, for a panel that shows one of several.
class ConsoleToolPanelBody extends StatelessWidget {
  final String title;
  final Widget? header, leading, end;
  final double endAir;
  final bool busy;
  final List<Widget> children, keys;
  const ConsoleToolPanelBody({
    super.key,
    required this.title,
    this.header,
    this.leading,
    this.end,
    this.endAir = AppDesign.keyAir,
    this.busy = false,
    this.children = const [],
    this.keys = const [],
  });

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      ConsolePanelTitle(
        title,
        leading: leading,
        end: end,
        endAir: endAir,
        busy: busy,
        child: header,
      ),
      Flexible(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(
            AppDesign.spaceMd,
            AppDesign.spaceXs,
            AppDesign.spaceMd,
            AppDesign.spaceMd,
          ),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: AppDesign.spaceMd,
            children: [
              ...children,
              if (keys.isNotEmpty)
                ConsoleKeys(
                  fill: true,
                  leastWidth: AppDesign.touchTarget * 2,
                  children: keys,
                ),
            ],
          ),
        ),
      ),
    ],
  );
}
