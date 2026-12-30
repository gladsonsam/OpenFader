import 'package:flutter/foundation.dart' show listEquals;
import 'package:material_ui/material_ui.dart';

import '../core/channel_views.dart';
import '../core/take_check.dart';
import '../core/take_mix.dart';
import '../ui/console.dart';
import 'channel/eq_line.dart';
import 'channel_symbol.dart';

/// The picture and the color family of a track.
enum TrackLook {
  voice('vocal1'),
  backing('vocal2'),
  speech('headset'),
  drums('drumkit'),
  kick('kick'),
  snare('snare'),
  cymbals('cymbals'),
  bass('bass1'),
  acoustic('acoustic1'),
  electric('guitar1'),
  keys('piano'),
  mix('mixer'),
  other('tracks');

  const TrackLook(this.symbol);
  final String symbol;

  factory TrackLook.of(MixRole role) => switch (role) {
    MixRole.leadVocal => voice,
    MixRole.backingVocal => backing,
    MixRole.speech => speech,
    MixRole.drums => drums,
    MixRole.kick => kick,
    MixRole.snare => snare,
    MixRole.cymbals => cymbals,
    MixRole.bass => bass,
    MixRole.acousticGuitar => acoustic,
    MixRole.electricGuitar => electric,
    MixRole.keys => keys,
    MixRole.other => other,
    MixRole.mainMix => mix,
  };

  /// A guess for tracks that nobody has listened to yet. A name that says
  /// nothing is most often that of a singer.
  factory TrackLook.named(String name) {
    final words = name.toLowerCase();
    for (final (look, pattern) in _names) {
      if (pattern.hasMatch(words)) return look;
    }
    return RegExp(r'^(track|ch|channel|input|aux|line)?\W*\d*$').hasMatch(words)
        ? other
        : voice;
  }

  static final _names = [
    for (final (look, words) in const [
      (kick, r'kick|\bbd\b|bass drum'),
      (snare, r'snare|\bsn\b|\bsd\b'),
      (cymbals, r'cymbal|overhead|\boh\b|hi-?hat|\bhh\b|\bride\b'),
      (drums, r'drum|\btoms?\b|octapad|\bspd\b|perc|cajon'),
      (bass, r'\bbass\b'),
      (acoustic, r'acoustic|\bag\b|\bacc?\b'),
      (electric, r'electric|guitar|\be?gt?r\b|\beg\b'),
      (keys, r'key|piano|synth|organ|\bpad'),
      (mix, r'main|\bmix\b|\blr\b|master|stream'),
      (speech, r'speak|speech|pastor|headset|lectern|pulpit|\btalk|announce'),
      (backing, r'choir|\bbgv?s?\b|\bbvs?\b|backing'),
      (voice, r'vox|voc|sing|\blead\b|\bmic'),
      (other, r'track|click|laptop|\bpc\b|video|playback|\bfx\b|usb'),
    ])
      (look, RegExp(words)),
  ];

  Color color(ConsolePalette p) => p.readable(switch (this) {
    voice || backing || speech => p.arrangementGold,
    drums || kick || snare || cymbals => p.arrangementOrange,
    bass => p.arrangementPurple,
    acoustic || electric => p.meter,
    keys => p.arrangementBlue,
    mix || other => p.arrangementGrey,
  });
}

/// The instrument of a track in its color.
class TrackBadge extends StatelessWidget {
  const TrackBadge(
    this.look, {
    super.key,
    this.dim = false,
    this.asks = false,
    this.icon,
  });
  final TrackLook look;

  /// Instead of an instrument, for what several tracks have.
  final IconData? icon;

  /// For what is not in use.
  final bool dim;

  /// Whether the instrument is a guess that a person should look at.
  final bool asks;

  static const size = AppDesign.keyRegularHeight;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final color = icon != null
        ? p.mutedText
        : dim
        ? p.disabledText
        : look.color(p);
    return SizedBox.square(
      dimension: size,
      child: Stack(
        clipBehavior: Clip.none,
        children: [
          Positioned.fill(
            child: DecoratedBox(
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: color.withValues(alpha: dim ? .1 : .2),
              ),
              child: Padding(
                padding: const EdgeInsets.all(AppDesign.spaceSm),
                child: icon == null
                    ? ChannelSymbol(look.symbol, color: color)
                    : Icon(icon, size: AppDesign.iconSize, color: color),
              ),
            ),
          ),
          if (asks)
            Positioned(
              right: 0,
              top: 0,
              child: DecoratedBox(
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  color: p.meterAmber,
                  border: Border.all(
                    color: p.isLight ? p.text : p.well,
                    width: p.isLight ? 1 : 2,
                  ),
                ),
                child: const SizedBox.square(dimension: AppDesign.spaceMd),
              ),
            ),
        ],
      ),
    );
  }
}

/// What the filters of a mix do, over all frequencies.
List<double> mixEqResponse(Iterable<MixFilter> filters) {
  final cut = filters
      .where((filter) => filter.shape == EqFilterShape.lowCut)
      .firstOrNull;
  return eqResponseDb(
    ChannelEqVm(
      hpfOn: cut != null,
      hpfF: cut?.hz ?? 0,
      bands: [
        for (final (index, filter) in filters.indexed)
          if (filter.shape != EqFilterShape.lowCut)
            EqBandVm(
              band: index + 1,
              name: '',
              f: filter.hz,
              g: filter.db,
              q: filter.q ?? .7,
              shelfUsesQ: filter.q != null,
              type: filter.shape.value,
            ),
      ],
    ),
  );
}

List<double> checkEqResponse(Iterable<CheckFilter> filters) => mixEqResponse([
  for (final filter in filters)
    if (filter.bell case (:final db, :final q))
      MixFilter(EqFilterShape.bell, filter.hz, db: db, q: q)
    else
      MixFilter(EqFilterShape.lowCut, filter.hz),
]);

/// An EQ curve: what is raised above the line and what is cut below it.
class TrackEqPicture extends StatelessWidget {
  const TrackEqPicture(
    this.response,
    this.look, {
    super.key,
    this.large = false,
    this.dim = false,
    this.wide = false,
  });
  final List<double> response;
  final TrackLook look;

  /// With the places of the frequencies.
  final bool large;
  final bool dim;

  /// Where a row has room for more of it.
  final bool wide;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context).display;
    return SizedBox(
      width: large ? null : AppDesign.touchTarget * (wide ? 4 : 2),
      height: large ? AppDesign.touchTarget * 2 : AppDesign.actionLargeHeight,
      child: CustomPaint(
        painter: _EqPicture(
          p,
          response,
          dim ? p.disabledText : look.color(p),
          large
              ? consoleTextStyle(
                  context,
                  ConsoleTextRole.micro,
                ).copyWith(color: p.mutedText)
              : null,
        ),
      ),
    );
  }
}

class _EqPicture extends CustomPainter {
  const _EqPicture(this.palette, this.response, this.color, this.words);
  final ConsolePalette palette;
  final List<double> response;
  final Color color;
  final TextStyle? words;

  static const _marks = [(100.0, '100'), (1000.0, '1k'), (10000.0, '10k')];

  @override
  void paint(Canvas canvas, Size size) {
    final body = AppDesign.actionCorners.toRRect(Offset.zero & size);
    canvas
      ..drawRRect(body, Paint()..color = palette.eqBg)
      ..save()
      ..clipRRect(body);
    final zero = size.height / 2;
    final line = Paint()..color = palette.mutedText.withValues(alpha: .25);
    if (words != null) {
      for (final (hz, label) in _marks) {
        final x = EqGraphGeom.xOf(hz) / EqGraphGeom.w * size.width;
        canvas.drawLine(Offset(x, 0), Offset(x, size.height), line);
        final text = TextPainter(
          text: TextSpan(text: label, style: words),
          textDirection: TextDirection.ltr,
        )..layout();
        text
          ..paint(
            canvas,
            Offset(
              x + AppDesign.spaceXs,
              size.height - text.height - AppDesign.spaceXs / 2,
            ),
          )
          ..dispose();
      }
    }
    canvas.drawLine(Offset(0, zero), Offset(size.width, zero), line);
    double yOf(double db) =>
        (zero - db * size.height / 30).clamp(1.0, size.height - 1);
    final area = eqLine(response, size.width, yOf)
      ..lineTo(size.width, zero)
      ..lineTo(0, zero)
      ..close();
    canvas
      ..drawPath(area, Paint()..color = color.withValues(alpha: .35))
      ..drawPath(
        eqLine(response, size.width, yOf),
        Paint()
          ..color = color
          ..style = PaintingStyle.stroke
          ..strokeJoin = StrokeJoin.round
          ..strokeWidth = words == null ? 1.5 : 2,
      )
      ..restore();
  }

  @override
  bool shouldRepaint(_EqPicture old) =>
      old.palette != palette ||
      old.color != color ||
      old.words != words ||
      !listEquals(old.response, response);
}

/// A place on a line: between left and right, or of a fader. [from] is where
/// it was before.
class TrackPlacePicture extends StatelessWidget {
  /// From -1 to 1, with a mark in the middle.
  const TrackPlacePicture.pan(double pan, this.look, {super.key, this.width})
    : at = (pan + 1) / 2,
      from = .5,
      centre = true;

  /// Of faders, in dB.
  TrackPlacePicture.fader(
    double db,
    double before,
    this.look, {
    super.key,
    this.width,
  }) : at = _faderAt(db),
       from = _faderAt(before),
       centre = false;

  final double at, from;
  final bool centre;
  final TrackLook look;
  final double? width;

  /// About as on a fader: most of the way is for what is loud.
  static double _faderAt(double db) => db.isNaN || db <= -60
      ? 0
      : db < -30
      ? (db + 60) / 30 * .25
      : (.25 + (db + 30) / 40 * .75).clamp(0.0, 1.0);

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return SizedBox(
      width: width ?? AppDesign.touchTarget * 1.5,
      height: AppDesign.actionLargeHeight,
      child: CustomPaint(
        painter: _PlacePicture(
          p,
          look.color(p),
          at,
          from,
          centre
              ? consoleTextStyle(
                  context,
                  ConsoleTextRole.micro,
                  tone: ConsoleTextTone.muted,
                )
              : null,
        ),
      ),
    );
  }
}

class _PlacePicture extends CustomPainter {
  const _PlacePicture(
    this.palette,
    this.color,
    this.at,
    this.from,
    this.sides,
  );
  final ConsolePalette palette;
  final Color color;
  final double at, from;

  /// Of the letters for left and right, for a place between them.
  final TextStyle? sides;

  @override
  void paint(Canvas canvas, Size size) {
    const knob = AppDesign.spaceSm - 1;
    final y = size.height / 2;
    final centre = sides != null;
    final edge = centre ? AppDesign.spaceLg : knob;
    double x(double place) => edge + place * (size.width - 2 * edge);
    if (centre) {
      for (final (label, middle) in [('L', 3.0), ('R', size.width - 3)]) {
        final text = TextPainter(
          text: TextSpan(text: label, style: sides),
          textDirection: TextDirection.ltr,
        )..layout();
        text
          ..paint(
            canvas,
            Offset(middle - text.width / 2, y - text.height / 2),
          )
          ..dispose();
      }
    }
    final rail = Paint()
      ..color = palette.lineCtl
      ..strokeWidth = AppDesign.spaceXs
      ..strokeCap = StrokeCap.round;
    canvas.drawLine(Offset(x(0), y), Offset(x(1), y), rail);
    if (centre) {
      canvas.drawLine(
        Offset(x(.5), y - knob),
        Offset(x(.5), y + knob),
        Paint()
          ..color = palette.lineCtl
          ..strokeWidth = 2,
      );
    }
    canvas.drawLine(
      Offset(x(from), y),
      Offset(x(at), y),
      Paint()
        ..color = color.withValues(alpha: .6)
        ..strokeWidth = AppDesign.spaceXs,
    );
    canvas.drawCircle(Offset(x(at), y), knob, Paint()..color = color);
    if (!centre) {
      // Where it is now, also where that is the same place.
      final over = (x(at) - x(from)).abs() < knob * 2;
      if (!over) {
        canvas.drawCircle(
          Offset(x(from), y),
          knob - 1,
          Paint()..color = palette.well,
        );
      }
      canvas.drawCircle(
        Offset(x(from), y),
        knob - 1,
        Paint()
          ..color = over ? palette.text : palette.mutedText
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2,
      );
    }
  }

  @override
  bool shouldRepaint(_PlacePicture old) =>
      old.palette != palette ||
      old.color != color ||
      old.at != at ||
      old.from != from ||
      old.sides != sides;
}

/// A track in a list: its badge, its name and what is shown of it in pictures.
/// More of it is told below the row once it is [open].
class TrackRow extends StatelessWidget {
  const TrackRow({
    super.key,
    required this.look,
    required this.title,
    this.detail,
    this.detailTone = ConsoleTextTone.muted,
    this.dim = false,
    this.asks = false,
    this.icon,
    this.lead,
    this.pictures = const [],
    this.keys = const [],
    this.open = false,
    this.onTap,
    this.onBadge,
    this.badgeLabel,
    this.semanticLabel,
  });
  final TrackLook look;
  final String title;
  final String? detail;
  final ConsoleTextTone detailTone;
  final bool dim, asks;
  final IconData? icon;

  /// Before the badge.
  final Widget? lead;
  final List<Widget> pictures;

  /// At the end, each for something of its own.
  final List<Widget> keys;
  final bool open;
  final VoidCallback? onTap;

  /// Opens choices beside the badge.
  final ValueChanged<BuildContext>? onBadge;
  final String? badgeLabel, semanticLabel;

  static double heightOf(BuildContext context) =>
      ConsoleSectionRow.twoLinesOf(context);

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final height = heightOf(context);
    final badge = TrackBadge(look, dim: dim, asks: asks, icon: icon);
    const inset = AppDesign.spaceMd;
    final keyed = onBadge != null;
    return Material(
      color: open ? p.selected : p.rowSurface,
      child: SizedBox(
        height: height,
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            ?lead,
            if (keyed)
              Builder(
                builder: (anchor) => Semantics(
                  button: true,
                  label: badgeLabel,
                  excludeSemantics: true,
                  onTap: () => onBadge!(anchor),
                  child: InkWell(
                    onTap: () => onBadge!(anchor),
                    child: Padding(
                      padding: EdgeInsets.only(
                        left: lead == null ? inset : 0,
                        right: AppDesign.spaceSm,
                      ),
                      child: Center(child: badge),
                    ),
                  ),
                ),
              ),
            Expanded(
              child: Semantics(
                button: onTap != null,
                expanded: onTap == null ? null : open,
                label: semanticLabel ?? [title, ?detail].join(', '),
                excludeSemantics: true,
                onTap: onTap,
                child: InkWell(
                  onTap: onTap,
                  child: Padding(
                    padding: EdgeInsets.only(
                      left: keyed || lead != null ? 0 : inset,
                      right: inset,
                    ),
                    child: Row(
                      spacing: inset,
                      children: [
                        if (!keyed) badge,
                        Expanded(
                          child: Column(
                            mainAxisAlignment: MainAxisAlignment.center,
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              ConsoleText(
                                title,
                                role: ConsoleTextRole.controlLabel,
                                weight: FontWeight.w600,
                                tone: dim
                                    ? ConsoleTextTone.muted
                                    : ConsoleTextTone.normal,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                shrinks: false,
                              ),
                              if (detail != null)
                                ConsoleText(
                                  detail!,
                                  role: ConsoleTextRole.smallLabel,
                                  tone: detailTone,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  shrinks: false,
                                ),
                            ],
                          ),
                        ),
                        ...pictures,
                      ],
                    ),
                  ),
                ),
              ),
            ),
            for (final key in keys) ...[
              ColoredBox(color: p.line, child: const SizedBox(width: 1)),
              key,
            ],
          ],
        ),
      ),
    );
  }
}

/// Values with their names above them, side by side.
class TrackValues extends StatelessWidget {
  const TrackValues(this.values, {super.key});
  final List<(String, String)> values;

  @override
  Widget build(BuildContext context) => Wrap(
    spacing: MediaQuery.sizeOf(context).width < AppDesign.narrowBreakpoint
        ? AppDesign.spaceMd
        : AppDesign.spaceXl,
    runSpacing: AppDesign.spaceSm,
    children: [
      for (final (name, value) in values)
        Semantics(
          label: '$name $value',
          excludeSemantics: true,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              if (name.isNotEmpty)
                ConsoleText(
                  name,
                  role: ConsoleTextRole.caption,
                  tone: ConsoleTextTone.muted,
                ),
              ConsoleText(value, role: ConsoleTextRole.compactParameterValue),
            ],
          ),
        ),
    ],
  );
}

/// Tracks that there is little to tell about, with what they have in common.
class TrackGroup extends StatelessWidget {
  const TrackGroup({
    super.key,
    required this.title,
    required this.icon,
    required this.tracks,
    this.good = false,
  });
  final String title;
  final IconData icon;

  /// The [value] is told after the name.
  final List<({String name, TrackLook look, Widget? value})> tracks;
  final bool good;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Padding(
      padding: AppDesign.panelPadding,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: AppDesign.spaceSm,
        children: [
          Row(
            spacing: AppDesign.spaceSm,
            children: [
              Icon(
                icon,
                size: AppDesign.removeIconSize,
                color: good ? p.success : p.mutedText,
              ),
              Flexible(
                child: ConsoleText(
                  title,
                  role: ConsoleTextRole.smallLabel,
                  tone: ConsoleTextTone.muted,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ],
          ),
          LayoutBuilder(
            builder: (context, box) {
              const gap = AppDesign.spaceMd;
              final columns = box.maxWidth < AppDesign.dialogMaxWidth
                  ? 2
                  : tracks.any((track) => track.value != null)
                  ? 3
                  : 4;
              return Wrap(
                spacing: gap,
                runSpacing: AppDesign.spaceSm,
                children: [
                  for (final (:name, :look, :value) in tracks)
                    SizedBox(
                      width: (box.maxWidth - gap * (columns - 1)) / columns - .1,
                      child: Row(
                        spacing: AppDesign.spaceSm,
                        children: [
                          TrackBadge(look, dim: !good && value == null),
                          Expanded(
                            child: ConsoleText(
                              name,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              shrinks: false,
                            ),
                          ),
                          ?value,
                        ],
                      ),
                    ),
                ],
              );
            },
          ),
        ],
      ),
    );
  }
}

/// Play or stop, and the sound before and after a change. One of the two plays
/// it that way when nothing is played.
class BeforeAfterKeys extends StatelessWidget {
  const BeforeAfterKeys({
    super.key,
    required this.plays,
    required this.after,
    required this.onStop,
    required this.onHear,
    this.reason,
  });
  final bool plays, after;

  /// Null while neither can be used.
  final VoidCallback? onStop;
  final ValueChanged<bool>? onHear;
  final String? reason;

  @override
  Widget build(BuildContext context) => ConsoleSectionRow(
    height: AppDesign.controlHeight,
    children: [
      ConsoleKey(
        label: plays ? 'Stop' : 'Play',
        width: AppDesign.touchTarget * 1.5,
        height: AppDesign.controlHeight,
        glyph: Icon(
          plays ? Icons.stop : Icons.play_arrow,
          size: AppDesign.iconSize,
        ),
        section: true,
        onPressed: plays
            ? onStop
            : onHear == null
            ? null
            : () => onHear!(true),
        unavailableReason: reason,
      ),
      for (final (label, value) in const [('Before', false), ('After', true)])
        Expanded(
          child: ConsoleKey(
            label: label,
            height: AppDesign.controlHeight,
            section: true,
            toggle: true,
            on: after == value,
            onPressed: onHear == null ? null : () => onHear!(value),
            unavailableReason: reason,
          ),
        ),
    ],
  );
}

/// The title of a panel, with what its marks stand for at the other end.
class MarkedTitle extends StatelessWidget {
  const MarkedTitle({
    super.key,
    required this.title,
    this.detail,
    required this.marks,
  });
  final String title;
  final String? detail;

  /// A ring or a filled dot, its color and its name.
  final List<({bool ring, Color color, String name})> marks;

  @override
  Widget build(BuildContext context) => Row(
    spacing: AppDesign.spaceMd,
    children: [
      Expanded(
        child: Semantics(
          header: true,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              ConsoleText(
                title,
                role: ConsoleTextRole.sectionTitle,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
              if (detail != null)
                ConsoleText(
                  detail!,
                  role: ConsoleTextRole.caption,
                  tone: ConsoleTextTone.muted,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
            ],
          ),
        ),
      ),
      for (final (:ring, :color, :name) in marks)
        Row(
          mainAxisSize: MainAxisSize.min,
          spacing: AppDesign.spaceSm,
          children: [
            DecoratedBox(
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: ring ? null : color,
                border: ring ? Border.all(color: color, width: 2) : null,
              ),
              child: const SizedBox.square(dimension: AppDesign.spaceMd),
            ),
            ConsoleText(
              name,
              role: ConsoleTextRole.smallLabel,
              tone: ConsoleTextTone.muted,
            ),
          ],
        ),
    ],
  );
}
