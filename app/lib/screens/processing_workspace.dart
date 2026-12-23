part of 'channel.dart';

class _ProcessingButton extends StatelessWidget {
  final String label;
  final String? detail, semanticsLabel;
  final bool active;
  final bool? enabled;

  /// Paints the key as wide as its place, so that keys in a row end in line.
  final bool fill;
  final double fontSize;
  final VoidCallback? onTap;
  const _ProcessingButton(
      {required this.label,
      this.detail,
      this.semanticsLabel,
      this.active = false,
      this.enabled,
      this.fill = false,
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
          expand: fill,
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

/// A name and its control on one line, in the columns of the sliders.
class _ValueRow extends StatelessWidget {
  final String label;
  final Widget child;
  const _ValueRow({required this.label, required this.child});

  @override
  Widget build(BuildContext context) => Row(children: [
        SizedBox(
            width: AppDesign.inlineLabelWidth,
            child: ExcludeSemantics(
                child: ConsoleText(label,
                    role: ConsoleTextRole.body,
                    tone: ConsoleTextTone.muted,
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis))),
        const SizedBox(width: AppDesign.spaceSm),
        Expanded(child: child),
      ]);
}

/// The value of a choice. A tap opens the others.
class _ValueKey extends StatelessWidget {
  final String label, value;
  final bool linked;
  final String? unavailableReason;
  final VoidCallback? onTap;
  const _ValueKey(
      {required this.label,
      required this.value,
      required this.onTap,
      this.linked = false,
      this.unavailableReason});

  @override
  Widget build(BuildContext context) => ConsoleKey(
      expand: true,
      label: value,
      semanticLabel: '$label, $value',
      unavailableReason: unavailableReason,
      horizontalPadding: AppDesign.spaceSm,
      glyph: Row(mainAxisSize: MainAxisSize.min, children: [
        Flexible(
            child: ConsoleShrink(child: Text(value, maxLines: 1, overflow: TextOverflow.ellipsis))),
        if (linked) const _LinkedEditIcon(),
        const Icon(Icons.arrow_drop_down, size: AppDesign.iconSize),
      ]),
      onPressed: onTap);
}

// Focus-aware sliders hand typed entry to the page's topbar.

/// EQ, Gate and Compressor share this frame, so switching between them moves
/// nothing. The graph is sized from the page alone, never from what is below.
class _ProcessorFrame extends StatelessWidget {
  final Widget graph;

  /// The on key, and a control at the far end of the row under the graph.
  final Widget power;
  final Widget? end;
  final ProcessorPresetKind presets;
  final ChannelStore store;

  /// Further sections of the panel, and what stands on its own below it.
  final List<Widget> sections;
  final Widget? below;

  /// What the graph cannot show, below everything else.
  final String? note;
  final bool dimmed;

  /// On a phone on its side: [sections] beside the graph, or [rows] high below
  /// it, and more keys next to the on key.
  final bool beside;
  final double rows;
  final List<Widget> keys;
  const _ProcessorFrame({
    this.beside = false,
    this.rows = 0,
    this.keys = const [],
    required this.store,
    required this.graph,
    required this.power,
    this.end,
    required this.presets,
    this.sections = const [],
    this.below,
    this.note,
    this.dimmed = false,
  });

  /// Just over half of the page, so the controls below stay in reach.
  static double graphHeight(double page) => math.max(
    AppDesign.touchTarget * 4,
    page * .54 - AppDesign.controlBarMinHeight,
  );

  Widget? _note() => switch (note) {
    final note? => ConsoleText(
      note,
      role: ConsoleTextRole.caption,
      tone: ConsoleTextTone.muted,
    ),
    null => null,
  };

  Widget _presetsKey(BuildContext context, {required bool short}) => SizedBox(
    width: AppDesign.touchTarget * (short ? 1.25 : 3),
    child: ConsoleKey(
      section: true,
      label: 'Presets',
      horizontalPadding: AppDesign.spaceXs,
      glyph: short
          ? const Icon(Icons.folder_outlined, size: AppDesign.iconSize)
          : const Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Flexible(
                  child: ConsoleShrink(child: Text(
                    'Presets',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  )),
                ),
                Icon(Icons.arrow_drop_down, size: AppDesign.iconSize),
              ],
            ),
      onPressed: () => showProcessorPresetLibrary(
        context,
        store,
        presets,
        store.capturePresetTarget(presets),
      ),
    ),
  );

  /// A phone on its side: all of it in sight, with the height for the graph.
  Widget _sideways(BuildContext context, double page) {
    final p = ConsolePalette.of(context);
    final row = ConsoleSectionRow.heightOf(context) + 1;
    final panel = ConsoleSections(
      children: [
        SizedBox(
          height: math.max(
            AppDesign.touchTarget * 3,
            page - row - (beside ? 0 : rows),
          ),
          child: Opacity(opacity: dimmed ? p.dimmed(.55) : 1, child: graph),
        ),
        if (!beside) ...sections,
        ConsoleSectionRow(
          children: [
            Expanded(child: power),
            for (final key in keys) Expanded(child: key),
            _presetsKey(context, short: true),
            ?end,
          ],
        ),
      ],
    );
    return !beside
        ? panel
        : Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            spacing: AppDesign.spaceSm,
            children: [
              Expanded(child: panel),
              Expanded(
                // Both panels end in line.
                child: ConstrainedBox(
                  constraints: BoxConstraints(minHeight: page),
                  child: ConsoleSections(children: sections),
                ),
              ),
            ],
          );
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, bounds) {
      if (AppDesign.landscapePhone(MediaQuery.sizeOf(context))) {
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: AppDesign.spaceSm,
          children: [_sideways(context, bounds.minHeight), ?below, ?_note()],
        );
      }
      final p = ConsolePalette.of(context);
      final short = bounds.maxWidth < AppDesign.touchTarget * 9;
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: AppDesign.spaceSm,
        children: [
          ConsoleSections(
            children: [
              SizedBox(
                height: graphHeight(bounds.minHeight),
                child: Opacity(
                  opacity: dimmed ? p.dimmed(.55) : 1,
                  child: graph,
                ),
              ),
              ConsoleSectionRow(
                children: [
                  if (short)
                    Expanded(child: power)
                  else
                    SizedBox(width: AppDesign.touchTarget * 4, child: power),
                  _presetsKey(context, short: short),
                  if (!short) const Spacer(),
                  ?end,
                ],
              ),
              ...sections,
            ],
          ),
          ?below,
          ?_note(),
        ],
      );
    },
  );
}
