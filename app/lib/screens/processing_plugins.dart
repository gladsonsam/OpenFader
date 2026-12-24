part of 'channel.dart';

/// The way to the plugins of this channel, after the processing of the mixer.
class _PluginEntry extends StatelessWidget {
  final VoidCallback onTap;

  /// In the row under the page rather than in the menu beside it.
  final bool narrow;
  const _PluginEntry({required this.onTap, this.narrow = false});

  static double heightOf(BuildContext context) =>
      ConsoleSectionRow.heightOf(context);

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final icon = Icon(
      Icons.extension_outlined,
      size: AppDesign.iconSize,
      color: palette.mutedText,
    );
    const name = ConsoleText(
      'Plugins',
      role: ConsoleTextRole.controlLabel,
      weight: FontWeight.w600,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
    );
    return Semantics(
      button: true,
      excludeSemantics: true,
      label: 'Plugins of this channel',
      onTap: onTap,
      child: narrow
          ? Material(
              color: palette.navigationTile,
              child: InkWell(
                onTap: onTap,
                child: Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  spacing: AppDesign.spaceSm,
                  children: [name, icon],
                ),
              ),
            )
          // Not a part of the mixer, so on a surface of its own.
          : ConsoleSections(
              children: [
                SizedBox(
                  height: heightOf(context),
                  child: InkWell(
                    onTap: onTap,
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: AppDesign.spaceMd,
                      ),
                      child: Row(
                        spacing: AppDesign.spaceSm,
                        children: [
                          Expanded(child: name),
                          icon,
                        ],
                      ),
                    ),
                  ),
                ),
              ],
            ),
    );
  }
}
