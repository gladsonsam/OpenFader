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
  final double? height;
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
      this.height,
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
          height: height,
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
        value: detail,
        onTap: usable ? onTap : null,
        excludeSemantics: true,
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
        ConsoleRowName(label, width: AppDesign.inlineLabelWidth),
        const SizedBox(width: AppDesign.spaceSm),
        Expanded(child: child),
      ]);
}

/// The value of a choice. A tap opens the others.
class _ValueKey extends StatelessWidget {
  final String label, value;
  final bool linked;
  final double? height;
  final VoidCallback? onTap;
  const _ValueKey(
      {required this.label,
      required this.value,
      required this.onTap,
      this.height,
      this.linked = false});

  @override
  Widget build(BuildContext context) => ConsoleKey(
      expand: true,
      height: height,
      label: value,
      semanticLabel: '$label, $value',
      glyph: ConsoleSelectFace(value,
          mark: linked ? const _LinkedEditIcon() : null),
      onPressed: onTap);
}

/// Opens one part of a channel over its page. It stays with the channel it was
/// opened for.
Future<void> _openPart(
  BuildContext context,
  ChannelStore store, {
  required String title,
  required ValueChanged<ChannelFocus> onFocus,
  required List<Widget> Function(
    BuildContext context,
    ValueChanged<ChannelFocus> onFocus,
  )
  parts,
}) {
  final same = _sameStrip(store);
  return showConsoleDialog<void>(
    context,
    builder: (_) => _TypedValues(
      onFocus: onFocus,
      builder: (onFocus) => ListenableBuilder(
        listenable: store,
        builder: (context, _) => ConsoleToolPanel(
          title: title,
          children: [
            Flexible(
              child: SingleChildScrollView(
                padding: const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceXs,
                ),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  spacing: AppDesign.spaceMd,
                  children: same()
                      ? parts(context, onFocus)
                      : const [
                          ConsoleText(
                            'The channel changed. Open this again.',
                            role: ConsoleTextRole.body,
                            tone: ConsoleTextTone.muted,
                          ),
                        ],
                ),
              ),
            ),
          ],
        ),
      ),
    ),
  );
}

// Focus-aware sliders hand typed entry to the page's topbar.

/// The frame of a processor of a channel, with its presets in the menu.
class _ProcessorFrame extends StatelessWidget {
  final Widget? graph;
  final String title;
  final bool on;

  /// Null where the mixer has no switch for it.
  final VoidCallback? onToggle;

  /// A key before the menu.
  final Widget? end;

  /// In the menu after the presets.
  final List<ConsoleMoreAction> more;
  final ProcessorPresetKind presets;
  final ChannelStore store;
  final List<Widget> panels;
  final String? note;
  const _ProcessorFrame({
    required this.store,
    required this.graph,
    required this.title,
    required this.on,
    required this.onToggle,
    this.end,
    this.more = const [],
    required this.presets,
    this.panels = const [],
    this.note,
  });

  @override
  Widget build(BuildContext context) => ConsoleProcessorFrame(
    title: title,
    on: on,
    onToggle: onToggle,
    end: end,
    more: [
      ConsoleMoreAction(
        'Presets',
        Icons.folder_outlined,
        (context) => showProcessorPresetLibrary(
          context,
          store,
          presets,
          store.capturePresetTarget(presets),
        ),
      ),
      ...more,
    ],
    graph: graph,
    panels: panels,
    note: note,
  );
}
