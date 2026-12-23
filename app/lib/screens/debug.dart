// Debug inspector: raw engine state for verification, not design display.
// Screens stay constructor-injected so Area A can implement the store.
import 'package:material_ui/material_ui.dart';
import 'package:flutter/foundation.dart';

import '../ui/console.dart';
import '../core/mixer_check.dart';
import '../core/provider_diagnostics.dart';
import 'debug_diagnostics.dart';
import 'debug_mixer_check.dart';

class DebugSection {
  final String title;
  final List<String> lines;

  const DebugSection({required this.title, required this.lines});
}

// Implemented by the shell over the live engine.
abstract class DebugStore extends ChangeNotifier {
  int get tick;
  List<DebugSection> get sections;
  ProviderDiagnostics? get diagnostics;
  void requestDiagnostics(int offset);
  List<double> get spark; // meter levels 0..1

  /// Whether the connected mixer can be checked without changing it.
  bool get canCheckMixer;
  MixerCheck? get mixerCheck;
  void checkMixer(bool run);

  /// False when the person closed the file dialog.
  Future<bool> saveMixerCheck();

  Future<void> refresh();
  void sendHello();
  void sendStats();
  void scan();
  void requestInfo();
}

class U4DebugPage extends StatefulWidget {
  final DebugStore store;

  const U4DebugPage({super.key, required this.store});

  @override
  State<U4DebugPage> createState() => _U4DebugPageState();
}

class _U4DebugPageState extends State<U4DebugPage> {
  @override
  void initState() {
    super.initState();
    widget.store.refresh();
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: ConsolePalette.of(context).page,
      body: SafeArea(
        child: ListenableBuilder(
          listenable: widget.store,
          builder: (context, _) {
            final store = widget.store;
            final palette = ConsolePalette.of(context);
            return SingleChildScrollView(
              padding: const EdgeInsets.all(AppDesign.spaceMd),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  if (store.canCheckMixer) ...[
                    DebugMixerCheck(
                      check: store.mixerCheck,
                      onStart: () => store.checkMixer(true),
                      onStop: () => store.checkMixer(false),
                      onSave: store.saveMixerCheck,
                    ),
                    const SizedBox(height: AppDesign.spaceMd),
                  ],
                  ConsoleSections(
                    children: [
                      ConsoleSectionRow(
                        children: [
                          _Probe(label: 'Hello', onTap: store.sendHello),
                          _Probe(label: 'Stats', onTap: store.sendStats),
                          _Probe(label: 'Scan', onTap: store.scan),
                          _Probe(label: 'Info', onTap: store.requestInfo),
                          _Probe(label: 'Refresh', onTap: () => store.refresh()),
                        ],
                      ),
                    ],
                  ),
                  ConsoleSectionTitle('Meters, tick ${store.tick}'),
                  ConsoleSections(
                    children: [
                      CustomPaint(
                        size: const Size(double.infinity, 64),
                        painter:
                            _SparkPainter(levels: store.spark, palette: palette),
                      ),
                    ],
                  ),
                  DebugDiagnostics(
                    snapshot: store.diagnostics,
                    onPage: store.requestDiagnostics,
                  ),
                  for (final s in store.sections) ...[
                    ConsoleSectionTitle(s.title),
                    ConsoleSections(
                      children: [
                        Padding(
                          padding: AppDesign.panelPadding,
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              for (final l in s.lines)
                                Text(l,
                                    style: AppDesign.text(
                                        family: 'monospace',
                                        size: AppDesign.minorText,
                                        height: 1.45,
                                        color: palette.text)),
                            ],
                          ),
                        ),
                      ],
                    ),
                  ],
                ],
              ),
            );
          },
        ),
      ),
    );
  }
}

class _Probe extends StatelessWidget {
  final String label;
  final VoidCallback onTap;

  const _Probe({required this.label, required this.onTap});

  @override
  Widget build(BuildContext context) => Expanded(
    child: ConsoleKey(
      label: label,
      section: true,
      horizontalPadding: AppDesign.spaceXs,
      onPressed: onTap,
    ),
  );
}

class _SparkPainter extends CustomPainter {
  final List<double> levels;

  final ConsolePalette palette;

  _SparkPainter({required List<double> levels, required this.palette})
      : levels = List<double>.unmodifiable(levels);

  @override
  void paint(Canvas canvas, Size size) {
    final n = levels.length;
    if (n == 0 || size.height <= 0) return;
    final w = size.width / n;
    for (var i = 0; i < n; i++) {
      if (!levels[i].isFinite) continue;
      final v = levels[i].clamp(0.0, 1.0);
      final h = v * size.height;
      canvas.drawRect(
        Rect.fromLTWH(i * w, size.height - h, (w - 1).clamp(1.0, w), h),
        Paint()..color = v > 0.966 ? palette.meterRed : palette.accent,
      );
      canvas.drawRect(
        Rect.fromLTWH(i * w, size.height - h, (w - 1).clamp(1.0, w), 1),
        Paint()..color = palette.peakLine,
      );
    }
  }

  @override
  bool shouldRepaint(_SparkPainter old) =>
      old.palette != palette || !listEquals(old.levels, levels);
}
