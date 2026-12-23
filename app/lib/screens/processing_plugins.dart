part of 'channel.dart';

/// The way to the plugins of this channel, after the processing of the mixer.
class _PluginEntry extends StatelessWidget {
  final VoidCallback onTap;

  /// In the row under the page rather than in the menu beside it.
  final bool narrow;
  const _PluginEntry({required this.onTap, this.narrow = false});

  static const height = AppDesign.controlHeight + AppDesign.spaceSm;

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final icon = Icon(
      Icons.extension_outlined,
      size: AppDesign.iconSize,
      color: palette.mutedText,
    );
    final name = ConsoleText(
      'Plugins',
      role: narrow ? ConsoleTextRole.body : ConsoleTextRole.sectionTitle,
      weight: FontWeight.w600,
      tone: ConsoleTextTone.muted,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
    );
    return Semantics(
      button: true,
      excludeSemantics: true,
      label: 'Plugins of this channel',
      onTap: onTap,
      child: SizedBox(
        height: narrow ? null : height,
        child: Material(
          color: narrow ? palette.navigationTile : palette.tileBg,
          shape: narrow
              ? null
              : RoundedRectangleBorder(
                  borderRadius: AppDesign.radius,
                  side: BorderSide(color: palette.tileBorder),
                ),
          child: InkWell(
            onTap: onTap,
            borderRadius: narrow ? null : AppDesign.radius,
            child: Padding(
              padding: const EdgeInsets.symmetric(
                horizontal: AppDesign.spaceSm,
              ),
              child: narrow
                  ? Column(
                      mainAxisAlignment: MainAxisAlignment.center,
                      spacing: AppDesign.spaceSm,
                      children: [name, icon],
                    )
                  : Row(
                      spacing: AppDesign.spaceSm,
                      children: [
                        icon,
                        Expanded(child: name),
                      ],
                    ),
            ),
          ),
        ),
      ),
    );
  }
}
