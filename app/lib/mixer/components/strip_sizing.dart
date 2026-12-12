import 'package:material_ui/material_ui.dart';

import '../../settings/prefs.dart';
import '../../ui/console.dart';
import '../strip_layout.dart';

/// Use the same controls in Appearance and on the live surface. The popover
/// never selects a channel or touches the mixer protocol.
Future<void> showStripSizing(BuildContext anchor) async {
  final prefs = PrefsService.instance;
  final previous = prefs.stripLayout;
  await showAnchoredPopover<void>(anchor, (context) {
    return SingleChildScrollView(
      padding: AppDesign.panelPadding,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Row(
            children: [
              const Expanded(
                child: ConsoleText(
                  'Strip heights',
                  role: ConsoleTextRole.sectionTitle,
                ),
              ),
              ConsoleButton(
                label: 'Undo',
                variant: ConsoleButtonVariant.quiet,
                onPressed: () => prefs.setStripLayout(previous),
              ),
              ConsoleButton(
                label: 'Done',
                onPressed: () => Navigator.pop(context),
              ),
            ],
          ),
          ListenableBuilder(
            listenable: prefs,
            builder: (context, _) =>
                StripSizingControls(prefs: prefs, quick: true),
          ),
        ],
      ),
    );
  });
}

class StripSizingControls extends StatelessWidget {
  const StripSizingControls({
    super.key,
    required this.prefs,
    this.quick = false,
  });
  final bool quick;
  final PrefsService prefs;

  @override
  Widget build(BuildContext context) {
    final layout = prefs.stripLayout;
    final rows = [
      StripElement.fader,
      for (final row in layout.visibleOrder)
        if (row != StripElement.fader) row,
    ];
    final reset = ConsoleButton(
      label: 'Auto size',
      onPressed: () => prefs.setStripLayout(
        layout.copyWith(
          sizes: const {},
          faderWeight: StripLayout.defaultFaderWeight,
        ),
      ),
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (!quick) ...[
          Row(
            children: [
              const Expanded(
                child: ConsoleText(
                  'Row heights',
                  role: ConsoleTextRole.controlLabel,
                ),
              ),
              reset,
            ],
          ),
          const ConsoleText(
            'A longer fader leaves less room for other controls. Sizes adapt to the available height.',
            tone: ConsoleTextTone.muted,
          ),
          const SizedBox(height: AppDesign.spaceSm),
        ],
        for (final row in rows)
          _HeightSlider(
            key: ValueKey(row),
            row: row,
            value: layout.adjustment(row),
            onChanged: (v) => prefs.setStripLayoutDebounced(
              prefs.stripLayout.withSize(row, v),
            ),
          ),
        if (layout.shows(StripElement.processing)) ...[
          if (!quick) const SizedBox(height: AppDesign.spaceSm),
          if (!quick)
            const ConsoleText(
              'Processing preview',
              role: ConsoleTextRole.controlLabel,
            ),
          const SizedBox(height: AppDesign.spaceXs),
          Wrap(
            spacing: AppDesign.spaceSm,
            children: [
              for (final part in StripPreview.values)
                ConsoleKey(
                  label: part.label,
                  toggle: true,
                  tone: ConsoleKeyTone.accent,
                  semanticLabel: 'Show ${part.label} on strips',
                  on: layout.previews.contains(part),
                  onPressed: () => prefs.setStripLayout(
                    layout.withPreview(part, !layout.previews.contains(part)),
                  ),
                ),
            ],
          ),
        ],
        if (quick)
          Row(
            children: [
              const Expanded(child: ConsoleText('Processing')),
              ConsoleSwitch(
                label: 'Show processing on strips',
                value: layout.shows(StripElement.processing),
                onChanged: (v) => prefs.setStripLayout(
                  layout.withVisibility(StripElement.processing, v),
                ),
              ),
              const SizedBox(width: AppDesign.spaceSm),
              reset,
            ],
          ),
      ],
    );
  }
}

class _HeightSlider extends StatelessWidget {
  const _HeightSlider({
    super.key,
    required this.row,
    required this.value,
    required this.onChanged,
  });
  final StripElement row;
  final double value;
  final ValueChanged<double> onChanged;

  static String _label(double value) {
    final step = (value * 10).round();
    return step == 0
        ? 'Auto'
        : step > 0
        ? '+$step'
        : '$step';
  }

  @override
  Widget build(BuildContext context) => Row(
    children: [
      SizedBox(
        width: AppDesign.inlineLabelWidth,
        child: ConsoleText(
          row.label,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
      ),
      Expanded(
        child: Semantics(
          label: '${row.label} height',
          child: Slider(
            value: value,
            min: -1,
            max: 1,
            divisions: 20,
            label: _label(value),
            semanticFormatterCallback: _label,
            onChanged: onChanged,
          ),
        ),
      ),
      SizedBox(
        width: AppDesign.touchTarget,
        child: ConsoleText(
          _label(value),
          textAlign: TextAlign.end,
          tone: value == 0 ? ConsoleTextTone.muted : ConsoleTextTone.accent,
        ),
      ),
    ],
  );
}
