part of 'channel.dart';

/// The picker owns no subscription. The graph stays readable behind it,
/// and a changed measurement makes the open menu read-only.
void _showSourcePicker(
  BuildContext anchor,
  ChannelStore store,
  Object owner,
  SpectrumSourceView view,
  bool Function() current,
) {
  if (!anchor.mounted || !current()) return;
  final options = store.spectrumSourceOptions(view, owner: owner);
  showAnchoredPopover<void>(label: 'Analyzer source', anchor, width: 304, (context) {
    final palette = ConsolePalette.of(context);
    bool valid() => current() && view == store.spectrumSource(owner);
    void choose({SpectrumSourceOption? pin, bool? priority}) {
      if (!context.mounted || ModalRoute.of(context)?.isCurrent != true) return;
      if (valid()) {
        store.setSpectrumSource(
          view,
          owner: owner,
          pin: pin,
          priority: priority,
        );
      }
      Navigator.pop(context);
    }

    void togglePriority() => choose(priority: view.priority != true);

    Widget row(SpectrumSourceOption? option) {
      final selected = option?.ch == view.pinned;
      final solo =
          option != null &&
          view.priority == true &&
          option.ch == view.actual &&
          option.ch != view.base;
      final label = option?.label ?? 'Follow channel';
      final name = option?.name ?? '';
      final tint = solo
          ? palette.amber
          : selected
          ? palette.accent
          : palette.mutedText;
      return Semantics(
        selected: selected,
        button: true,
        child: Ink(
          color: selected ? palette.processingSelected : null,
          child: InkWell(
            onTap: () => choose(pin: option),
            child: Container(
              constraints: const BoxConstraints(
                minHeight: AppDesign.touchTarget,
              ),
              padding: const EdgeInsets.symmetric(
                horizontal: AppDesign.spaceMd,
                vertical: AppDesign.spaceXs,
              ),
              child: Row(
                children: [
                  SizedBox(
                    width: 20,
                    child: solo || selected
                        ? Icon(
                            solo ? Icons.headphones : Icons.check,
                            size: 18,
                            color: tint,
                          )
                        : null,
                  ),
                  const SizedBox(width: AppDesign.spaceSm),
                  Expanded(
                    child: ConsoleShrink(child: Text(
                      name.isEmpty ? label : name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: consoleTextStyle(context, ConsoleTextRole.body).copyWith(color: solo || selected ? tint : palette.text),
                    )),
                  ),
                  if (name.isNotEmpty && name != label) ...[
                    const SizedBox(width: 8),
                    Flexible(
                      child: ConsoleShrink(child: Text(
                        label,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: consoleTextStyle(context, ConsoleTextRole.smallLabel).copyWith(color: palette.mutedText),
                      )),
                    ),
                  ],
                  if (option != null && selected) ...[
                    const SizedBox(width: 6),
                    Icon(Icons.push_pin, size: 15, color: palette.accent),
                  ],
                ],
              ),
            ),
          ),
        ),
      );
    }

    return ListenableBuilder(
      listenable: Listenable.merge([store, store.audioSpectrum]),
      builder: (context, child) => valid()
          ? child!
          : ConsoleButton(label: 'Source changed', variant: ConsoleButtonVariant.quiet, onPressed: () => Navigator.pop(context)),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxHeight: 352),
        child: ListView(
          padding: const EdgeInsets.symmetric(vertical: 4),
          shrinkWrap: true,
          primary: false,
          children: [
            if (view.actual != null) row(null),
            if (view.priority case final priority?)
              Semantics(
                container: true,
                excludeSemantics: true,
                button: true,
                enabled: true,
                label: 'Solo priority',
                toggled: priority,
                onTap: togglePriority,
                child: InkWell(
                  onTap: togglePriority,
                  child: Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: AppDesign.spaceMd,
                    ),
                    child: Row(
                      children: [
                        Expanded(
                          child: Text(
                            'Solo priority',
                            style: consoleTextStyle(context, ConsoleTextRole.body).copyWith(color: palette.text),
                          ),
                        ),
                        IgnorePointer(
                          child: ConsoleToggle(
                            label: 'Solo priority',
                            value: priority,
                            onChanged: null,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            if (options.isNotEmpty)
              Divider(height: 1, color: palette.linePanel),
            for (final option in options) row(option),
          ],
        ),
      ),
    );
  });
}

class _RtaBadge extends StatelessWidget {
  final AudioSpectrumFrame frame;
  final bool pinned;
  final String? name;
  const _RtaBadge({required this.frame, required this.pinned, this.name});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final solo = frame.priorityBase != null && frame.priorityBase != frame.ch;
    final tint = solo ? palette.amber : palette.accent;
    final alias = name?.trim() ?? '';
    final display = alias.isEmpty || alias == frame.source
        ? frame.source
        : '${frame.source} · $alias';
    return Semantics(
      excludeSemantics: true,
      label:
          '${solo
              ? 'Solo'
              : pinned
              ? 'Pinned'
              : 'Analyzer'} $display',
      child: DecoratedBox(
        decoration: BoxDecoration(
          borderRadius: AppDesign.radius,
          color: palette.panel.withValues(alpha: .92),
          border: Border.all(color: tint.withValues(alpha: .48)),
        ),
        child: Padding(
          padding: const EdgeInsets.symmetric(
            horizontal: AppDesign.spaceSm,
            vertical: AppDesign.spaceXs,
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(
                solo
                    ? Icons.headphones
                    : pinned
                    ? Icons.push_pin
                    : Icons.graphic_eq,
                size: 14,
                color: tint,
              ),
              const SizedBox(width: AppDesign.spaceXs),
              Flexible(
                child: ConsoleShrink(child: Text(
                  display,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: consoleTextStyle(context, ConsoleTextRole.smallLabel).copyWith(color: tint, fontWeight: FontWeight.w600),
                )),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
