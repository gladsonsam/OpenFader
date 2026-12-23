/// A check of the connected mixer that only reads: its progress, then its
/// result.
class MixerCheck {
  final int done, total;
  final bool running, passed;
  final String summary;

  /// Functions that may not work, one line each.
  final List<String> affected;

  /// The text to attach to a report. Null when the check could not start.
  final String? report;

  const MixerCheck._({
    this.done = 0,
    this.total = 0,
    this.running = false,
    this.passed = false,
    this.summary = '',
    this.affected = const [],
    this.report,
  });

  static const starting = MixerCheck._(running: true);

  static MixerCheck? fromFrame(Map<String, dynamic> frame) {
    final result = frame['result'];
    if (result is Map) {
      final report = result['report'];
      final affected = result['affected'];
      return MixerCheck._(
        passed: result['passed'] == true,
        summary: '${result['summary'] ?? ''}',
        affected: affected is List ? List.unmodifiable(affected.whereType<String>()) : const [],
        report: report is String ? report : null,
      );
    }
    final done = frame['done'];
    final total = frame['total'];
    if (done is! int || total is! int || done < 0 || done > total) return null;
    return MixerCheck._(done: done, total: total, running: true);
  }

  double? get progress => total == 0 ? null : done / total;
}
