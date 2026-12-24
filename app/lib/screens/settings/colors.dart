part of '../settings.dart';

class _ThemeDetail extends StatelessWidget {
  final PrefsService prefs;
  const _ThemeDetail({required this.prefs});

  @override
  Widget build(BuildContext context) => ConsoleSections(
    children: [
      _LookRow(prefs),
      _SwitchRow(
        'High contrast',
        value: prefs.highContrast,
        onChanged: prefs.setHighContrast,
      ),
      _AccentRow(prefs),
    ],
  );
}

/// Dark or light, each shown as the mixer in small.
class _LookRow extends StatelessWidget {
  final PrefsService prefs;
  const _LookRow(this.prefs);

  Widget _picture(BuildContext context, Brightness brightness) {
    final palette = ConsolePalette.of(context)
        .copyWith(brightness: brightness, contrast: prefs.highContrast);
    return Theme(
      data: Theme.of(context).copyWith(extensions: [palette]),
      child: ColoredBox(
        color: palette.background,
        child: Padding(
          padding: const EdgeInsets.all(AppDesign.spaceXs),
          child: PagePicture(palette.tapes, main: palette.accentFill),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return _Findable(
      label: 'Appearance',
      child: Padding(
        padding: const EdgeInsets.all(AppDesign.spaceLg),
        child: Row(
          spacing: AppDesign.spaceSm,
          children: [
            for (final (value, label) in const [
              ('dark', 'Dark'),
              ('light', 'Light'),
            ])
              Flexible(
                child: ConstrainedBox(
                  constraints: const BoxConstraints(
                    maxWidth: AppDesign.touchTarget * 4,
                  ),
                  child: _Swatch(
                    label: label,
                    selected: prefs.appearance == value,
                    onTap: () => prefs.setAppearance(value),
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        SizedBox(
                          height: AppDesign.touchTarget * 1.5,
                          width: double.infinity,
                          child: _picture(
                            context,
                            value == 'light'
                                ? Brightness.light
                                : Brightness.dark,
                          ),
                        ),
                        Padding(
                          padding: const EdgeInsets.all(AppDesign.spaceXs),
                          child: ConsoleText(
                            label,
                            weight: FontWeight.w600,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

/// The accents to choose from and one of your own.
class _AccentRow extends StatelessWidget {
  final PrefsService prefs;
  const _AccentRow(this.prefs);

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final own = ConsolePalette.isAccentCode(prefs.accent);
    Widget dot(ConsolePalette look, {bool on = false, IconData? icon}) =>
        SizedBox.square(
          dimension: AppDesign.touchTarget,
          child: Padding(
            padding: const EdgeInsets.all(AppDesign.spaceXs),
            child: DecoratedBox(
              decoration: BoxDecoration(
                color: icon == Icons.add ? p.chip : look.accentFill,
                borderRadius: AppDesign.radius,
              ),
              child: icon == null && !on
                  ? null
                  : Icon(
                      icon ?? Icons.check,
                      size: AppDesign.iconSize,
                      color: icon == Icons.add
                          ? p.text
                          : p.inkOn(look.accentFill),
                    ),
            ),
          ),
        );
    return _Findable(
      label: 'Accent color',
      child: ConsolePreferenceRow(
        label: 'Accent color',
        inset: AppDesign.spaceLg,
        minHeight: ConsoleLinkRow.heightOf(context),
        trailing: Wrap(
          children: [
            for (final (value, label) in const [
              ('lime', 'Lime'),
              ('ocean', 'Ocean'),
              ('violet', 'Violet'),
            ])
              _Swatch(
                label: label,
                selected: prefs.accent == value,
                onTap: () => prefs.setAccent(value),
                child: dot(
                  p.copyWith(accentName: value),
                  on: prefs.accent == value,
                ),
              ),
            Builder(
              builder: (anchor) => _Swatch(
                label: 'Your own color',
                selected: own,
                onTap: () => showAnchoredPopover<void>(
                  label: 'Your own color',
                  anchor,
                  (_) => _AccentPicker(prefs),
                ),
                child: dot(p, icon: own ? Icons.edit_outlined : Icons.add),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// Something to tap that shows what it sets.
class _Swatch extends StatelessWidget {
  final String label;
  final bool selected;
  final FutureOr<void> Function() onTap;
  final Widget child;
  const _Swatch({
    required this.label,
    required this.selected,
    required this.onTap,
    required this.child,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    void tap() => _runSettingsAction(context, onTap);
    return Semantics(
      button: true,
      excludeSemantics: true,
      selected: selected,
      label: label,
      onTap: tap,
      child: Tooltip(
        message: label,
        child: Material(
          color: Colors.transparent,
          clipBehavior: Clip.antiAlias,
          shape: RoundedRectangleBorder(
            borderRadius: AppDesign.radius,
            side: BorderSide(
              color: selected ? p.text : Colors.transparent,
              width: 2,
            ),
          ),
          child: InkWell(onTap: tap, child: child),
        ),
      ),
    );
  }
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
