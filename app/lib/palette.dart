import 'package:material_ui/material_ui.dart';

/// Immutable semantic colors for one app tree. Resolve in build and pass the
/// snapshot into painters; never read a process-wide mutable palette in paint.
@immutable
class ConsolePalette extends ThemeExtension<ConsolePalette> {
  final Brightness brightness;

  /// The name of an accent, or a colour as [accentCode] writes it.
  final String accentName;

  /// Black or white surfaces with clear lines and text.
  final bool contrast;

  /// A dark display on a light page.
  final bool inset;
  const ConsolePalette({
    this.brightness = Brightness.dark,
    this.accentName = 'lime',
    this.contrast = false,
    this.inset = false,
  });
  static ConsolePalette of(BuildContext context) =>
      Theme.of(context).extension<ConsolePalette>() ?? const ConsolePalette();

  bool get isLight => brightness == Brightness.light;
  Color pair(int dark, int light, [int? strongDark, int? strongLight]) => Color(

    contrast
        ? isLight
              ? strongLight ?? light
              : strongDark ?? dark
        : isLight
        ? light
        : dark,
  );

  static String accentCode(Color color) =>
      '#${(color.toARGB32() & 0xffffff).toRadixString(16).padLeft(6, '0')}';
  static final _code = RegExp(r'^#[0-9a-f]{6}$');
  static bool isAccentCode(String? name) =>
      name != null && _code.hasMatch(name);
  static Color accentOfCode(String code) =>
      Color(0xff000000 | int.parse(code.substring(1), radix: 16));

  /// The hues an accent may have. Red is for mute and yellow for solo, so a
  /// selected key never looks like one of them.
  static const firstAccentHue = 64.0, lastAccentHue = 320.0;

  /// The code with its hue moved to the nearest one that is allowed.
  static String allowedAccent(String code) {
    final color = HSVColor.fromColor(accentOfCode(code));
    if (color.saturation == 0 ||
        color.hue >= firstAccentHue && color.hue <= lastAccentHue) {
      return code;
    }
    final toLast = (color.hue - lastAccentHue) % 360;
    final toFirst = (firstAccentHue - color.hue) % 360;
    return accentCode(
      color.withHue(toLast < toFirst ? lastAccentHue : firstAccentHue).toColor(),
    );
  }

  static double _ratio(Color a, Color b) {
    final x = a.computeLuminance() + .05, y = b.computeLuminance() + .05;
    return x > y ? x / y : y / x;
  }

  static final _own = <(String, bool, bool), Color>{};

  /// A chosen colour, lighter or darker until it can be read on the page.
  Color _ownAccent() => _own.putIfAbsent(
    (accentName, isLight, contrast),
    () => _clear(accentOfCode(accentName), background),
  );

  static final _signals = <(Color, bool), Color>{};

  /// [tint] itself where it can be read on [ground], or else its nearest step.
  Color _clear(Color tint, Color ground) {
    var color = HSLColor.fromColor(tint);
    final least = contrast ? 7.0 : 4.5;
    var result = tint;
    while (_ratio(result, ground) < least &&
        (isLight ? color.lightness > 0 : color.lightness < 1)) {
      color = color.withLightness(
        (color.lightness + (isLight ? -.02 : .02)).clamp(0, 1),
      );
      result = color.toColor();
    }
    return result;
  }

  Color get arrangementLane => pair(0xff171717, 0xffc8c8c8, 0xff171717, 0xffffffff);
  Color get arrangementLaneAlt => pair(0xff191919, 0xffbebebe, 0xff191919, 0xffececec);
  Color get arrangementGrid => pair(0xff1f1f1f, 0xff8a8a8a, 0xff1f1f1f, 0xff6a6a6a);
  Color get arrangementGold => const Color(0xffe0b75f);
  Color get arrangementBlue => const Color(0xff7fb7c9);
  Color get arrangementOrange => const Color(0xffe08f5f);
  Color get arrangementPurple => const Color(0xffc79ae0);
  Color get arrangementGrey => const Color(0xffb5b5b5);
  Color get recorderMuted => pair(0xffb5b5b5, 0xff101010, 0xffffffff, 0xff000000);
  Color get background => pair(0xff1c1c1c, 0xffa2a2a2, 0xff000000, 0xffb8b8b8);
  Color get selected => pair(0xff232323, 0xffb6b6b6, 0xff1c1c1c, 0xffd4d4d4);
  Color get well => pair(0xff080808, 0xffc8c8c8, 0xff000000, 0xffffffff);
  Color get panel => pair(0xff0f0f0f, 0xffcccccc, 0xff000000, 0xffffffff);
  Color get control => pair(0xff343434, 0xffdcdcdc, 0xff2a2a2a, 0xfff4f4f4);
  Color get processingPanel => pair(0xff242424, 0xffc8c8c8, 0xff0a0a0a, 0xffffffff);
  Color get navigationTile => pair(0xff181818, 0xffd8d8d8, 0xff000000, 0xffffffff);
  Color get processingSelected => !isLight && !contrast && accentName == 'lime'
      ? const Color(0xff262b14)
      : selectionFill;
  Color get stripDivider => pair(0xff101010, 0xff4a4a4a, 0xff6e6e6e, 0xff000000);
  Color get line => pair(0xff2c2c2c, 0xff868686, 0xff8c8c8c, 0xff3a3a3a);
  Color get text => pair(0xffebebeb, 0xff000000, 0xffffffff, 0xff000000);
  Color get mutedText => pair(0xffa0a0a0, 0xff141414, 0xffe2e2e2, 0xff000000);
  /// On keys that cannot be used. High contrast has no muted text to tell.
  Color get disabledText => pair(0xffa0a0a0, 0xff4c4c4c, 0xff9a9a9a, 0xff4c4c4c);

  /// The accent as text, icon or line. On grey these are ink, as a bright
  /// color cannot be read there.
  Color get accent => isLight
      ? text
      : switch (accentName) {
          _ when isAccentCode(accentName) => _ownAccent(),
          'ocean' => const Color(0xff6bc9ff),
          'violet' => const Color(0xffc5a4ff),
          _ => const Color(0xffd6f13f),
        };

  /// What is on or primary.
  Color get accentFill => isLight
      ? copyWith(brightness: Brightness.dark).accent
      : accent;
  Color get onAccent => isAccentCode(accentName)
      ? inkOn(accentFill)
      : const Color(0xff101510);

  /// Seen through, as it also lies over waveforms and small graphs.
  Color get selectionFill => isLight
      ? accentFill.withValues(alpha: .5)
      : accent.withValues(alpha: contrast ? .24 : .09);
  Color get selectedLine => accent;
  /// Cameras read a code best in black on white, in every look.
  static const qrInk = Color(0xff000000), qrPaper = Color(0xffffffff);
  Color get meter => pair(0xffa8e05f, 0xff7fe03a);
  Color get amber => pair(0xffe0a400, 0xff4e2d00, 0xffffc21a, 0xff4e2d00);
  Color get mute => pair(0xffd63a2c, 0xffd0281c, 0xffc42818, 0xffa01510);
  Color get solo => pair(0xfff5c542, 0xfff7b500);
  Color get onDanger => const Color(0xffffffff);
  Color get onSolo => const Color(0xff272000);
  Color get bus => pair(0xff4aa8ff, 0xff0b3677, 0xff6bb8ff, 0xff0b3a80);
  Color get over => pair(0xff3d1006, 0xff7c140b);
  Color get greenBack => pair(0xff1a2a00, 0xff1c1c1c);
  Color get slot => pair(0xff161616, 0xffc8c8c8, 0xff000000, 0xffffffff);
  Color get slotBorder => pair(0xff2a2a2a, 0xff5a5a5a, 0xff8c8c8c, 0xff2a2a2a);
  Color get cap => pair(0xff3a3a3a, 0xfff6f6f6, 0xff3a3a3a, 0xffffffff);
  Color get knob => const Color(0xffd8d8d4);
  Color get panShape => pair(0xff4a4a4a, 0xff7e7e7e, 0xff7a7a7a, 0xff5a5a5a);
  Color get chip => pair(0xff262626, 0xffececec, 0xff1c1c1c, 0xffffffff);
  Color get rtaOutline => const Color(0xffa9ae98);
  Color get eqPreviewFill => const Color(0xff8d9378);
  Color get dynamicsFill =>
      success.withValues(alpha: .18);
  Color get eqPreviewCurve => const Color(0xfff6f9e4);
  Color get eqBg => inset ? const Color(0xff101010) : const Color(0xff1f2314);
  Color get comp => pair(0xffff4b06, 0xffff4b06, 0xffff6a30, 0xffff6a30);
  Color get phantom => pair(0xffef5548, 0xff750a04, 0xffff7a6e, 0xff870c05);
  Color get processingBlue => const Color(0xff59b0c4);
  Color get processingPurple => const Color(0xffa285d6);
  Color get errorContainer => pair(0xff3b1414, 0xfff8d8d2);
  Color get onErrorContainer => pair(0xffffb4a9, 0xff7c140b);
  Color get success => pair(0xffa8e05f, 0xff094316);
  Color get successContainer => pair(0xff1a2a12, 0xffcfe8d3);
  Color get onSuccessContainer => pair(0xffbce996, 0xff0a4a18);
  Color get overlay => text.withValues(alpha: .08);
  Color get panKnob => pair(0xffd8d8d4, 0xfff6f6f6, 0xffffffff, 0xffffffff);
  /// White on white cannot be seen without it.
  Color? get panKnobEdge => isLight && contrast ? capBorder : null;
  Color get panGrip => pair(0xff8e8e8a, 0xff7a7a7a, 0xff8e8e8a, 0xff5a5a5a);
  Color get capBorder => pair(0xff636363, 0xff2a2a2a, 0xffc8c8c8, 0xff000000);
  Color get faderSlot => pair(0xff161616, 0xff161616, 0xff161616, 0xff000000);
  Color get faderSlotBorder => pair(0xff2a2a2a, 0xff161616, 0xff8c8c8c, 0xff000000);
  Color get faderAccent => isLight ? text : accentFill;
  Color get meterClipBack => pair(0xff3d1006, 0xff2c1a18);
  Color get meterAmberBack => pair(0xff3a2600, 0xff181818, 0xff3a2600, 0xff000000);
  Color get meterGreenBack => pair(0xff1a2a00, 0xff181818, 0xff1a2a00, 0xff000000);
  Color get meterReduction => const Color(0xffff4b06);
  Color get capGrip => pair(0xff151515, 0xffa8a8a8, 0xff151515, 0xff8a8a8a);
  Color get capGripLight => pair(0xff585858, 0xffffffff);
  Color inkOn(Color fill) => fill.computeLuminance() > .179
      ? const Color(0xff080808)
      : const Color(0xffebebeb);

  // Where the two looks are built differently, not only coloured differently.
  // Dark: black panels on a dark page, told apart by their outline.
  // Light: grey panels, black only in slots and displays, white keys and caps.

  /// For graphs and their parts, which are dark displays in both looks.
  ConsolePalette get display =>
      isLight ? copyWith(brightness: Brightness.dark, inset: true) : this;

  /// Behind a graph that lies on a panel.
  Color get displayGround =>
      isLight ? const Color(0xff101010) : const Color(0x00000000);

  /// Under rows that lie on the panel of a strip.
  Color get rowSurface => isLight ? const Color(0x00000000) : well;

  /// An off key that is a section of the panel.
  Color get sectionKey => isLight ? keyFill : well;

  /// The main strip, so that it is not taken for a channel.
  Color get masterBody => isLight
      ? Color(contrast ? 0xff8a8a8a : 0xff747474)
      : processingPanel;
  Color get masterWell =>
      isLight ? Color(contrast ? 0xffd0d0d0 : 0xff878787) : well;
  Color get railSurface => isLight ? background : processingPanel;
  double get stripDividerWidth => isLight ? 2 : 1;
  Color get panelLine => isLight ? slotBorder : line;
  double get selectedWidth => isLight ? 3 : 1.5;

  /// Where a level, a reduction or a slider runs. What is lit in it takes its
  /// colour from [display].
  Color groove(Color dark) =>
      isLight ? Color(contrast ? 0xff000000 : 0xff161616) : dark;
  Color get sliderGrip => isLight ? panGrip : textSubtle;
  Color sliderFill(Color own, {required bool solid}) => isLight
      ? accentFill
      : solid
      ? own
      : own.withValues(alpha: .34);

  /// Whether a meter turns amber and red on its way up.
  bool get meterSteps => isLight;
  Color get capShadow =>
      isLight ? const Color(0x73000000) : const Color(0x00000000);

  /// A selected key without a body, which only its text would show.
  bool get quietFills => isLight;

  /// Around a control that has the keyboard focus.
  double get focusWidth => isLight ? 2 : 1;

  /// How much thinner a value is than the round slot it runs in.
  double get grooveEdge => isLight ? 2 : 0;

  /// The key of a small state, such as the phase, while it is on.
  Color get chipOn => isLight ? accentFill : chip;

  /// An icon whose colour alone tells that it is off.
  Color offIcon(Color dark) =>
      isLight ? Color(contrast ? 0xff5a5a5a : 0xff6a6a6a) : dark;

  /// A mark for something that is off, such as 48V.
  Color get offMark => isLight ? disabledText : mutedText;

  /// Solo and warnings as an icon or text, and not as a fill.
  Color get soloInk => isLight ? amber : solo;
  /// Solo as a small dot on a key.
  Color get soloMark => isLight ? const Color(0xff9a5a00) : solo;
  Color get warningInk => isLight ? amber : meterAmber;
  Color get navigationSelected => isLight ? navigationTile : processingSelected;
  Color get navigationMark =>
      isLight ? text : const Color(0x00000000);
  Color get menu => isLight ? panel : selected;

  /// A message for a moment, which may lie among panels.
  Color get notice => isLight ? chip : panel;

  /// What is off is dimmed on black only; on grey it could not be read.
  double dimmed(double dark) => isLight ? 1 : dark;

  /// A signal colour as text, icon or line: dark enough for the grey page, or
  /// light enough for a dark key.
  Color readable(Color tint) => isLight
      ? Color.lerp(tint == meterRed ? mute : tint, text, .55)!
      : tint == mute || tint == meterRed
      ? _redInk
      : _signals.putIfAbsent((tint, contrast), () => _clear(tint, keyFill));

  /// The red of a mute as text. The fill is too dark for that on black.
  Color get _redInk =>
      contrast ? const Color(0xffff7a6e) : const Color(0xfff66150);

  /// Text on a key filled with a colour that is not the accent.
  Color onFill(Color fill) => isLight ? inkOn(fill) : onAccent;

  /// Around a filled key and a switch, as a bright fill is close to the grey.
  Color? keyEdge(Color fill) =>
      isLight ? Color.lerp(fill, const Color(0xff000000), .67) : null;
  Color? get switchEdge => isLight ? keyBorder : null;

  /// One step heavier on grey.
  FontWeight weight(FontWeight dark) => isLight && dark.value < 700
      ? FontWeight.values[dark.value ~/ 100]
      : dark;

  // Rubber key surface (ui/controls/console_key.dart). Fills for tones are
  // derived from existing roles; these cover the matte body and pale tone.
  Color get keyFill => pair(0xff2b2b2b, 0xffececec, 0xff161616, 0xffffffff);
  Color get keyBorder => pair(0xff373737, 0xff6a6a6a, 0xffa0a0a0, 0xff2a2a2a);
  Color get keyPale => isLight ? cap : const Color(0xffd8d8d4);
  Color get onKeyPale => const Color(0xff1c1c1c);
  Color get keyPaleEdge => isLight ? capBorder : const Color(0xffa6a6a1);
  Color get keyHighlight => const Color(0x40ffffff);
  Color bandColor(int band) => switch (band) {
        0 => const Color(0xffa8e05f),
        1 => const Color(0xff59b0c4),
        2 => const Color(0xff6f8be0),
        3 => const Color(0xffa285d6),
        4 => const Color(0xffe083c5),
        5 => const Color(0xffff946e),
        6 => const Color(0xfff3cc59),
        7 => const Color(0xff52dc9c),
        8 => const Color(0xffff7388),
        _ => tapes[(band - 1) % tapes.length],
      };
  List<Color> get tapes => const [
        Color(0xffcc7e5b),
        Color(0xffcea94f),
        Color(0xffb5b556),
        Color(0xff6baf83),
        Color(0xff65aaa4),
        Color(0xff739dc7),
        Color(0xffa08ac7),
        Color(0xffc185a1)
      ];

  // Compatibility role names: all remain resolved from this same snapshot.
  Color get page => background;
  Color get headerBg => background;
  Color get lineHeader => line;
  Color get linePanel => line;
  Color get lineCtl => pair(0xff484848, 0xff6a6a6a, 0xffa0a0a0, 0xff2a2a2a);
  Color get railBorder => line;
  Color get divider => line;
  Color get tileBg => control;
  Color get tileBorder => line;
  Color get textSecondary => pair(0xffc8c8c8, 0xff000000, 0xffffffff, 0xff000000);
  Color get textSubtle => pair(0xff929292, 0xff202020, 0xffd0d0d0, 0xff000000);
  Color get meterGreen => meter;
  Color get meterAmber => pair(0xffe0a400, 0xffffb400);
  Color get meterRed => pair(0xffd63a2c, 0xffff3b28);
  Color get meterCover => meterGreenBack;
  Color get peakLine => text;
  Color get clipOn => meterRed;
  Color get clipOff => meterClipBack;
  Color get scaleTick => mutedText;
  Color get panFill => mutedText;

  @override
  ConsolePalette copyWith({
    Brightness? brightness,
    String? accentName,
    bool? contrast,
    bool? inset,
  }) => ConsolePalette(
    inset: inset ?? this.inset,
    contrast: contrast ?? this.contrast,
    brightness: brightness ?? this.brightness,
    accentName: accentName ?? this.accentName,
  );
  @override
  ConsolePalette lerp(covariant ConsolePalette? other, double t) =>
      other == null || t < .5 ? this : other;
  @override
  bool operator ==(Object other) =>
      other is ConsolePalette &&
      other.brightness == brightness &&
      other.accentName == accentName &&
      other.contrast == contrast &&
      other.inset == inset;
  @override
  int get hashCode => Object.hash(brightness, accentName, contrast, inset);
}
