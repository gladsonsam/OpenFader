part of 'channel.dart';

class _ProcessingButton extends StatelessWidget {
  final String label;
  final String? detail, semanticsLabel;
  final bool active;

  /// One of several, so [active] outlines it. Otherwise it is switched on.
  final bool choice;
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
      this.choice = false,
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
          outlined: choice,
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
  final VoidCallback? onTap;
  const _ValueKey(
      {required this.label,
      required this.value,
      required this.onTap,
      this.linked = false});

  @override
  Widget build(BuildContext context) => ConsoleKey(
      expand: true,
      label: value,
      semanticLabel: '$label, $value',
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
  final String title;
  final bool on;

  /// Null where the mixer has no switch for it.
  final VoidCallback? onToggle;

  /// A key after the presets.
  final Widget? end;
  final ProcessorPresetKind presets;
  final ChannelStore store;

  /// Under the graph, or beside it on a phone on its side. Each is a surface of
  /// its own.
  final List<Widget> panels;

  /// What the graph cannot show, below everything else.
  final String? note;
  const _ProcessorFrame({
    required this.store,
    required this.graph,
    required this.title,
    required this.on,
    required this.onToggle,
    this.end,
    required this.presets,
    this.panels = const [],
    this.note,
  });

  /// Half of the page, so the controls below stay in reach.
  static double graphHeight(double page) =>
      math.max(AppDesign.touchTarget * 4, page * .5 - AppDesign.controlBarMinHeight);

  static double _headHeight(BuildContext context) =>
      math.max(AppDesign.controlHeight, ConsoleSectionRow.heightOf(context));

  /// The switch and name of the processor over its graph.
  Widget _head(BuildContext context) => SizedBox(
    height: _headHeight(context),
    child: Padding(
      // In line with the panels below. The icons bring room of their own.
      padding: const EdgeInsets.only(
        left: AppDesign.spaceMd,
        right: AppDesign.spaceXs,
      ),
      child: Row(
        children: [
          Expanded(
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              excludeFromSemantics: true,
              onTap: onToggle,
              child: Row(
                spacing: AppDesign.spaceSm,
                children: [
                  if (onToggle case final toggle?)
                    ConsoleSwitch(
                      label: title,
                      value: on,
                      onChanged: (_) => toggle(),
                    ),
                  Expanded(
                    child: ConsoleText(
                      title,
                      role: ConsoleTextRole.sectionTitle,
                      maxLines: 1,
                    ),
                  ),
                ],
              ),
            ),
          ),
          Builder(
            builder: (context) => ConsoleIconButton(
              label: 'Presets',
              onPressed: () => showProcessorPresetLibrary(
                context,
                store,
                presets,
                store.capturePresetTarget(presets),
              ),
              child: const Icon(
                Icons.folder_outlined,
                size: AppDesign.iconSize,
              ),
            ),
          ),
          ?end,
        ],
      ),
    ),
  );

  Widget _graphPanel(BuildContext context, double height) => ConsoleSections(
    children: [
      Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _head(context),
          SizedBox(
            height: height,
            // The signal moves in it many times a second.
            child: RepaintBoundary(
              child: Opacity(
                opacity: on ? 1 : ConsolePalette.of(context).dimmed(.55),
                child: graph,
              ),
            ),
          ),
        ],
      ),
    ],
  );

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, bounds) {
      final page = bounds.minHeight;
      final sideways = AppDesign.landscapePhone(MediaQuery.sizeOf(context));
      final gap = sideways ? AppDesign.spaceSm : AppDesign.spaceMd;
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: gap,
        children: [
          if (sideways)
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              spacing: gap,
              children: [
                Expanded(
                  child: _graphPanel(
                    context,
                    math.max(
                      AppDesign.touchTarget * 3,
                      page - _headHeight(context),
                    ),
                  ),
                ),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    spacing: gap,
                    children: panels,
                  ),
                ),
              ],
            )
          else ...[
            _graphPanel(context, graphHeight(page)),
            ...panels,
          ],
          if (note case final note?)
            ConsoleText(
              note,
              role: ConsoleTextRole.caption,
              tone: ConsoleTextTone.muted,
            ),
        ],
      );
    },
  );
}
