part of '../settings.dart';

/// The accents to choose from and one of your own.
Widget _accent(BuildContext context, PrefsService prefs) {
  const own = 'own';
  final name = ConsolePalette.isAccentCode(prefs.accent) ? own : prefs.accent;
  const options = [
    ('lime', 'Lime'),
    ('ocean', 'Ocean'),
    ('violet', 'Violet'),
    (own, 'Your own'),
  ];
  return _Line(
    'Accent color',
    swatch: ConsolePalette.of(context).accentFill,
    value: [
      for (final (option, label) in options)
        if (option == name) label,
    ].join(),
    icon: Icons.arrow_drop_down,
    onTap: (line) async {
      final chosen = await showAnchoredMenu<String>(line, [
        for (final (option, label) in options)
          CheckedPopupMenuItem(
            value: option,
            checked: option == name,
            height: AppDesign.controlHeight,
            child: Text(label),
          ),
      ]);
      if (chosen == null || !line.mounted) return;
      if (chosen != own) return prefs.setAccent(chosen);
      await showAnchoredPopover<void>(
        label: 'Your own color',
        line,
        (_) => _AccentPicker(prefs),
      );
    },
  );
}

/// Two bars to drag: the color and how strong it is. The keys above show it.
class _AccentPicker extends StatefulWidget {
  final PrefsService prefs;
  const _AccentPicker(this.prefs);

  @override
  State<_AccentPicker> createState() => _AccentPickerState();
}

class _AccentPickerState extends State<_AccentPicker> {
  late HSVColor _color = HSVColor.fromColor(
    ConsolePalette.isAccentCode(widget.prefs.accent)
        ? ConsolePalette.accentOfCode(widget.prefs.accent)
        : ConsolePalette(accentName: widget.prefs.accent).accent,
  ).withValue(1);
  static const _first = ConsolePalette.firstAccentHue;
  static const _span = ConsolePalette.lastAccentHue - _first;

  void _save() => _runSettingsAction(
    context,
    () => widget.prefs.setAccent(ConsolePalette.accentCode(_color.toColor())),
  );

  @override
  Widget build(BuildContext context) {
    final look = ConsolePalette.of(context).copyWith(
      accentName: ConsolePalette.accentCode(_color.toColor()),
      contrast: widget.prefs.highContrast,
    );
    HSVColor hue(double at) => HSVColor.fromAHSV(1, _first + at * _span, 1, 1);
    return Padding(
      padding: const EdgeInsets.all(AppDesign.spaceLg),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        spacing: AppDesign.spaceSm,
        children: [
          Theme(
            data: Theme.of(context).copyWith(extensions: [look]),
            child: ExcludeSemantics(
              child: IgnorePointer(
                child: Row(
                  spacing: AppDesign.spaceSm,
                  children: [
                    for (final on in const [true, false])
                      Expanded(
                        child: ConsoleKey(
                          label: on ? 'On' : 'Off',
                          onPressed: () {},
                          on: on,
                          tone: ConsoleKeyTone.accent,
                          expand: true,
                        ),
                      ),
                  ],
                ),
              ),
            ),
          ),
          _ColorBar(
            label: 'Color',
            value: ((_color.hue - _first) / _span).clamp(0, 1),
            colors: [for (var i = 0; i <= 6; i++) hue(i / 6).toColor()],
            onChanged: (at) =>
                setState(() => _color = _color.withHue(_first + at * _span)),
            onEnd: _save,
          ),
          _ColorBar(
            label: 'Strength',
            value: _color.saturation,
            colors: [
              for (final strength in const [0.0, 1.0])
                _color.withSaturation(strength).toColor(),
            ],
            onChanged: (at) =>
                setState(() => _color = _color.withSaturation(at)),
            onEnd: _save,
          ),
        ],
      ),
    );
  }
}

class _ColorBar extends StatelessWidget {
  final String label;
  final double value;
  final List<Color> colors;
  final ValueChanged<double> onChanged;
  final VoidCallback onEnd;
  const _ColorBar({
    required this.label,
    required this.value,
    required this.colors,
    required this.onChanged,
    required this.onEnd,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    void step(double by) {
      onChanged((value + by).clamp(0, 1));
      onEnd();
    }

    String percent(double at) => '${(at.clamp(0, 1) * 100).round()}%';
    return Semantics(
      slider: true,
      label: label,
      value: percent(value),
      increasedValue: percent(value + .05),
      decreasedValue: percent(value - .05),
      onIncrease: () => step(.05),
      onDecrease: () => step(-.05),
      child: ConsoleFocus(
        onStep: (up) => step(up ? .05 : -.05),
        child: LayoutBuilder(
          builder: (context, box) {
            const knob = AppDesign.spaceXl;
            final room = box.maxWidth - knob;
            void move(Offset at) =>
                onChanged(((at.dx - knob / 2) / room).clamp(0, 1));
            return GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTapDown: (event) => move(event.localPosition),
              onTapUp: (_) => onEnd(),
              onHorizontalDragUpdate: (event) => move(event.localPosition),
              onHorizontalDragEnd: (_) => onEnd(),
              child: SizedBox(
                height: AppDesign.touchTarget,
                child: Stack(
                  alignment: Alignment.centerLeft,
                  children: [
                    Container(
                      height: AppDesign.spaceLg,
                      decoration: BoxDecoration(
                        borderRadius: AppDesign.radius,
                        gradient: LinearGradient(colors: colors),
                      ),
                    ),
                    Positioned(
                      left: value * room,
                      child: Container(
                        width: knob,
                        height: knob,
                        decoration: BoxDecoration(
                          color: Color.lerp(
                            colors[(value * (colors.length - 1)).floor()],
                            colors[(value * (colors.length - 1)).ceil()],
                            value * (colors.length - 1) % 1,
                          ),
                          shape: BoxShape.circle,
                          border: Border.all(color: p.text, width: 3),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            );
          },
        ),
      ),
    );
  }
}
