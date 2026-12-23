part of 'channel.dart';

class _ProcessingButton extends StatelessWidget {
  final String label;
  final String? detail, semanticsLabel;
  final bool active;
  final bool? enabled;
  final double fontSize;
  final VoidCallback? onTap;
  const _ProcessingButton(
      {required this.label,
      this.detail,
      this.semanticsLabel,
      this.active = false,
      this.enabled,
      this.fontSize = AppDesign.body,
      this.onTap});
  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final usable = enabled ?? onTap != null;
    if (detail == null) {
      return ConsoleKey(
          label: label,
          semanticLabel: semanticsLabel,
          toggle: active,
          on: active,
          tone: ConsoleKeyTone.accent,
          onPressed: usable ? onTap : null);
    }
    final skin = active
        ? RubberKeySkin.filled(p, p.accentFill, p.onAccent)
        : RubberKeySkin.off(p);
    final text = active
        ? p.onAccent
        : usable
            ? p.text
            : p.mutedText;
    return Semantics(
        button: true,
        enabled: usable,
        selected: active,
        label: semanticsLabel ?? label,
        child: InkWell(
            onTap: onTap,
            borderRadius: AppDesign.actionCorners,
            child: CustomPaint(
                painter: RubberKeyPainter(skin: skin),
                child: Container(
                    constraints: const BoxConstraints(
                        minWidth: AppDesign.touchTarget,
                        minHeight: AppDesign.touchTarget),
                    padding: AppDesign.controlPadding,
                    child: Column(
                        mainAxisAlignment: MainAxisAlignment.center,
                        mainAxisSize: MainAxisSize.min,
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(label,
                              style: AppDesign.type(fontSize,
                                  color: text, weight: FontWeight.w600)),
                          const SizedBox(height: AppDesign.spaceXs),
                          Text(detail!,
                              style: AppDesign.type(AppDesign.body,
                                  color: active ? p.onAccent : p.mutedText)),
                        ])))));
  }
}

// Focus-aware sliders hand typed entry to the page's topbar.

/// EQ, Gate and Compressor share this frame, so switching between them moves
/// nothing. The graph is sized from the page alone, never from what is below.
class _ProcessorFrame extends StatelessWidget {
  final Widget graph, controls;

  /// The on key, and a key at the far end of the row under the graph.
  final Widget power;
  final Widget? end;
  final ProcessorPresetKind presets;
  final ChannelStore store;

  /// What the graph cannot show, below everything else.
  final String? note;
  final bool dimmed;
  const _ProcessorFrame({
    required this.store,
    required this.graph,
    required this.power,
    this.end,
    required this.presets,
    required this.controls,
    this.note,
    this.dimmed = false,
  });

  static const footerHeight = AppDesign.touchTarget + AppDesign.spaceSm + 1;

  /// Just over half of the page, so the controls below stay in reach.
  static double cardHeight(double page) =>
      math.max(AppDesign.touchTarget * 4 + footerHeight, page * .54);

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, bounds) {
      final p = ConsolePalette.of(context);
      final size = ConsoleDensity.of(context).largeTargets
          ? ConsoleKeySize.regular
          : ConsoleKeySize.compact;
      const keyWidth = AppDesign.touchTarget * 2;
      final short =
          bounds.maxWidth < keyWidth * 4 + AppDesign.spaceMd * 2;
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          SizedBox(
            height: cardHeight(bounds.minHeight),
            child: DecoratedBox(
              decoration: BoxDecoration(
                color: p.panel,
                borderRadius: AppDesign.radius,
                border: Border.all(color: p.linePanel),
              ),
              child: ClipRRect(
                borderRadius: AppDesign.radius,
                child: Column(
                  children: [
                    Expanded(
                      child: Opacity(
                        opacity: dimmed ? p.dimmed(.55) : 1,
                        child: graph,
                      ),
                    ),
                    Container(
                      height: footerHeight,
                      padding: const EdgeInsets.symmetric(
                        horizontal: AppDesign.spaceMd,
                      ),
                      decoration: BoxDecoration(
                        border: Border(top: BorderSide(color: p.linePanel)),
                      ),
                      child: Row(
                        spacing: AppDesign.spaceSm,
                        children: [
                          SizedBox(width: keyWidth, child: power),
                          SizedBox(
                            width: short
                                ? AppDesign.touchTarget
                                : AppDesign.touchTarget * 3,
                            child: ConsoleKey(
                              expand: true,
                              label: 'Presets',
                              size: size,
                              glyph: short
                                  ? const Icon(
                                      Icons.folder_outlined,
                                      size: AppDesign.iconSize,
                                    )
                                  : const Row(
                                      mainAxisSize: MainAxisSize.min,
                                      children: [
                                        Flexible(
                                          child: Text(
                                            'Presets',
                                            maxLines: 1,
                                            overflow: TextOverflow.ellipsis,
                                          ),
                                        ),
                                        Icon(
                                          Icons.arrow_drop_down,
                                          size: AppDesign.iconSize,
                                        ),
                                      ],
                                    ),
                              onPressed: () => showProcessorPresetLibrary(
                                context,
                                store,
                                presets,
                                store.capturePresetTarget(presets),
                              ),
                            ),
                          ),
                          Expanded(
                            child: Align(
                              alignment: Alignment.centerRight,
                              child: end,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
          const SizedBox(height: AppDesign.spaceSm),
          controls,
          if (note case final note?)
            Padding(
              padding: const EdgeInsets.only(top: AppDesign.spaceSm),
              child: ConsoleText(
                note,
                role: ConsoleTextRole.caption,
                tone: ConsoleTextTone.muted,
              ),
            ),
        ],
      );
    },
  );
}
