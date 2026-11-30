import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';
import 'recorder.dart';

/// Per-channel input level tiles for the recording view. Tile count, names and
/// levels come from the recorder host; nothing here assumes a channel count.
/// No page-owned ticker: the shell's recorder store notifies each new meter
/// snapshot and the peak line decays against the wall clock on each rebuild.
class RecorderLevels extends StatefulWidget {
  const RecorderLevels({
    super.key,
    required this.store,
    required this.channels,
    required this.names,
    required this.recording,
  });
  final RecorderStore store;
  final int channels;
  final Map<int, String> names;
  final bool recording;

  @override
  State<RecorderLevels> createState() => _RecorderLevelsState();
}

/// Meter law: dBFS, linear between [_floorDb] and 0.
const double _floorDb = -60;
const double _amberDb = -18;
const double _redDb = -6;
const List<double> _scaleDb = [-6, -12, -24, -48];

/// Painted tile geometry. Tiles shrink with the allocated box and the grid
/// scrolls instead of squeezing the meter below [_minTileHeight].
const double _minTileWidth = 64;
const double _minTileHeight = 176;
const double _tileBar = 6;
const double _tilePeak = 3;
const double _holdSeconds = 1.4;
const double _fallDbPerSecond = 20;

double _meterFraction(double db) => ((db - _floorDb) / -_floorDb).clamp(0, 1);

double _linearToDb(double v) => v <= 0 ? -200 : 20 * math.log(v) / math.ln10;

class _RecorderLevelsState extends State<RecorderLevels> {
  List<double> _hold = const [];
  List<DateTime> _heldAt = const [];

  void _advance(List peaks, bool live) {
    final now = DateTime.now();
    if (_hold.length != widget.channels) {
      _hold = List.filled(widget.channels, _floorDb);
      _heldAt = List.filled(widget.channels, now);
    }
    for (var i = 0; i < widget.channels; i++) {
      final v = live && i < peaks.length && peaks[i] is num
          ? (peaks[i] as num).toDouble()
          : 0.0;
      final db = _linearToDb(v);
      final age = now.difference(_heldAt[i]).inMilliseconds / 1000;
      final decayed = age <= _holdSeconds
          ? _hold[i]
          : _hold[i] - (age - _holdSeconds) * _fallDbPerSecond;
      if (db >= decayed) {
        _hold[i] = db;
        _heldAt[i] = now;
      } else if (!live) {
        _hold[i] = _floorDb;
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final s = widget.store.state;
    final peaks = s['live_peaks'] is List ? s['live_peaks'] as List : const [];
    final live = widget.recording && peaks.isNotEmpty;
    _advance(peaks, live);
    final count = widget.channels;
    if (count == 0) {
      return Center(
        child: ConsoleText(
          'Channels appear when an audio interface is chosen.',
          tone: ConsoleTextTone.muted,
        ),
      );
    }
    return LayoutBuilder(
      builder: (context, box) {
        const gap = AppDesign.spaceSm;
        final columns = math
            .max(1, ((box.maxWidth + gap) / (_minTileWidth + gap)).floor())
            .clamp(1, count);
        // Prefer balanced rows (2 x 16 for 32 inputs) over a ragged last row.
        final rows = (count / columns).ceil();
        final balanced = (count / rows).ceil();
        final tileWidth = (box.maxWidth - gap * (balanced - 1)) / balanced;
        final fit = (box.maxHeight - gap * (rows - 1)) / rows;
        final tileHeight = math.max(_minTileHeight, fit);
        final scroll = fit < _minTileHeight;
        final grid = Wrap(
          spacing: gap,
          runSpacing: gap,
          children: [
            for (var i = 0; i < count; i++)
              SizedBox(
                width: tileWidth.floorToDouble(),
                height: tileHeight,
                child: _LevelTile(
                  index: i,
                  name: widget.names[i] ?? 'Channel ${i + 1}',
                  palette: p,
                  armed: widget.recording,
                  level: live && i < peaks.length && peaks[i] is num
                      ? _linearToDb((peaks[i] as num).toDouble())
                      : null,
                  peak: live ? _hold[i] : null,
                  colorIndex: i,
                ),
              ),
          ],
        );
        return scroll ? SingleChildScrollView(child: grid) : grid;
      },
    );
  }
}

Color levelChannelColor(ConsolePalette p, int i) => [
  p.arrangementGold,
  p.meter,
  p.arrangementBlue,
  p.arrangementOrange,
  p.arrangementPurple,
  p.arrangementGrey,
][i % 6];

class _LevelTile extends StatelessWidget {
  const _LevelTile({
    required this.index,
    required this.name,
    required this.palette,
    required this.armed,
    required this.level,
    required this.peak,
    required this.colorIndex,
  });
  final int index, colorIndex;
  final String name;
  final ConsolePalette palette;
  final bool armed;
  final double? level, peak;

  @override
  Widget build(BuildContext context) {
    final p = palette;
    final db = level;
    final readout = db == null || db <= _floorDb ? '' : '${db.round()}';
    return Semantics(
      container: true,
      label:
          'Channel ${index + 1}, $name, ${armed ? 'recording' : 'not recording'}'
          '${readout.isEmpty ? ', no signal' : ', $readout dB'}',
      excludeSemantics: true,
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: p.panel,
          border: Border.all(color: p.line),
          borderRadius: AppDesign.radius,
        ),
        child: ClipRRect(
          borderRadius: AppDesign.radius,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              ColoredBox(
                color: levelChannelColor(p, colorIndex),
                child: const SizedBox(height: _tileBar),
              ),
              const SizedBox(height: AppDesign.spaceSm),
              Center(
                child: ConsoleText(
                  '${index + 1}',
                  role: ConsoleTextRole.sectionTitle,
                  weight: FontWeight.w700,
                  tone: armed ? ConsoleTextTone.danger : ConsoleTextTone.subtle,
                ),
              ),
              Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceXs,
                ),
                child: ConsoleText(
                  name,
                  role: ConsoleTextRole.caption,
                  tone: ConsoleTextTone.muted,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  textAlign: TextAlign.center,
                ),
              ),
              const SizedBox(height: AppDesign.spaceSm),
              Expanded(
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: AppDesign.spaceSm,
                  ),
                  child: CustomPaint(
                    painter: _MeterPainter(
                      palette: p,
                      level: level,
                      peak: peak,
                      dim: !armed,
                    ),
                  ),
                ),
              ),
              SizedBox(
                height: AppDesign.touchTarget - AppDesign.spaceSm,
                child: Center(
                  child: ConsoleText(
                    readout.isEmpty ? '—' : readout,
                    role: ConsoleTextRole.body,
                    tone: readout.isEmpty
                        ? ConsoleTextTone.subtle
                        : ConsoleTextTone.normal,
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _MeterPainter extends CustomPainter {
  const _MeterPainter({
    required this.palette,
    required this.level,
    required this.peak,
    required this.dim,
  });
  final ConsolePalette palette;
  final double? level, peak;
  final bool dim;

  @override
  void paint(Canvas canvas, Size size) {
    final p = palette;
    // Well width follows the tile; scale labels sit to its right when they fit.
    final wellWidth = math.min(30.0, size.width * .42);
    final well = RRect.fromRectAndRadius(
      Rect.fromLTWH(0, 0, wellWidth, size.height),
      const Radius.circular(AppDesign.spaceXs + 3),
    );
    canvas.drawRRect(well, Paint()..color = p.well);
    canvas.save();
    canvas.clipRRect(well);
    final fill = _meterFraction(level ?? _floorDb);
    if (fill > 0) {
      final top = size.height * (1 - fill);
      for (final seg in [
        (_floorDb, _amberDb, p.meterGreen),
        (_amberDb, _redDb, p.meterAmber),
        (_redDb, 0.0, p.meterRed),
      ]) {
        final y0 = size.height * (1 - _meterFraction(seg.$2));
        final y1 = size.height * (1 - _meterFraction(seg.$1));
        final a = math.max(top, y0), b = y1;
        if (b > a) {
          canvas.drawRect(
            Rect.fromLTRB(0, a, wellWidth, b),
            Paint()..color = seg.$3.withValues(alpha: dim ? .4 : 1),
          );
        }
      }
    }
    final hold = peak;
    if (hold != null && hold > _floorDb) {
      final y = size.height * (1 - _meterFraction(hold));
      canvas.drawRect(
        Rect.fromLTWH(
          0,
          math.min(size.height - _tilePeak, y),
          wellWidth,
          _tilePeak,
        ),
        Paint()..color = p.text,
      );
    }
    canvas.restore();
    canvas.drawRRect(
      well.deflate(.5),
      Paint()
        ..style = PaintingStyle.stroke
        ..color = p.slotBorder,
    );
    final labelX = wellWidth + AppDesign.spaceSm;
    if (size.width - labelX < 22) return;
    var lastBottom = -double.infinity;
    for (final db in _scaleDb) {
      final text = TextPainter(
        text: TextSpan(
          text: '${db.round()}',
          style: AppDesign.type(AppDesign.minorText, color: p.textSubtle),
        ),
        textDirection: TextDirection.ltr,
      )..layout();
      final y = (size.height * (1 - _meterFraction(db)) - text.height / 2)
          .clamp(0.0, size.height - text.height);
      // Skip a tick label that would collide with the one above it.
      if (y < lastBottom) continue;
      text.paint(canvas, Offset(labelX, y));
      lastBottom = y + text.height;
    }
  }

  @override
  bool shouldRepaint(_MeterPainter old) =>
      old.palette != palette ||
      old.level != level ||
      old.peak != peak ||
      old.dim != dim;
}
