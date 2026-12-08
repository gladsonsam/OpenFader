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
        ? RubberKeySkin.filled(p, p.accent, p.onAccent)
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
