import 'plain_error.dart';

/// Local buttons and selective scene recalls share the read-only review
/// and single-use step flow. Only the exact published review can run.
abstract interface class LayerActionHandle {
  Future<void> reviewActions(bool Function() visible, void Function(LayerReview) update);
  Future<void> runActions(LayerReview reviewed);
  void cancelActions();
}

/// Scenes can also recall pan. Local shortcuts use explicit mute states
/// and whole fader presets supplied by the current mixer.
enum LayerField {
  mute('Mutes'),
  fader('Levels'),
  pan('Pan');

  final String title;
  const LayerField(this.title);

  LayerValue? parse(Object? raw) {
    if (this == mute) {
      return raw is bool ? (value: raw, label: raw ? 'Mute' : 'Unmute') : null;
    }
    if (raw is! Map) return null;
    final value = raw['value'], label = raw['label'];
    if (value is! num ||
        !value.isFinite ||
        this == fader && (value < 0 || value > 1) ||
        label is! String ||
        label.trim().isEmpty ||
        label.length > 40 ||
        RegExp(r'[\x00-\x1f\x7f]').hasMatch(label)) {
      return null;
    }
    return (value: value.toDouble(), label: label);
  }
}

typedef LayerValue = ({Object value, String label});
typedef LayerTarget = ({String strip, LayerField field, LayerValue target});
typedef SavedInput = ({
  LayerTarget action,
  String name,
  String source,
  String? partner,
  bool shared,
});

class SceneRecallMenu {
  final Map<LayerField, List<SavedInput>> inputs;
  final int limit;
  final String? unavailable;
  final LayerActionHandle? Function(LayerField field, Set<String> keys)? choose;

  /// The driver can offer explicit destinations even when no saved input
  /// matches the original layout. Listing destinations never prepares a write.
  final Future<SceneRemapMenu> Function()? loadRemap;

  const SceneRecallMenu(this.inputs, this.limit, this.choose, {this.loadRemap})
    : unavailable = null;
  const SceneRecallMenu.disabled([
    this.unavailable = 'Selective recall is not possible here.',
    this.loadRemap,
  ]) : inputs = const {},
       limit = 0,
       choose = null;
}

typedef SceneRemapTarget = ({String strip, String name, String source});

SceneRemapTarget? sceneRemapTarget(Object? strip, Object? name, Object? source) {
  if (strip is! String ||
      strip.trim().isEmpty ||
      strip.length > 128 ||
      name is! String ||
      name.length > 128 ||
      source is! String ||
      source.trim().isEmpty ||
      source.length > 256 ||
      RegExp(r'[\x00-\x1f\x7f]').hasMatch(strip + name + source)) {
    return null;
  }
  return (strip: strip, name: name, source: source);
}

/// Maps apply to this recall only. Omitted sources are skipped. The store
/// uses the inspected identity for each target and never accepts custom values.
class SceneRemapMenu {
  final Map<LayerField, List<SavedInput>> inputs;
  final List<SceneRemapTarget> destinations;
  final Map<String, String> excluded;
  final int limit;
  final String? unavailable;
  final bool Function(LayerField, String, String)? _canMap;
  final LayerActionHandle? Function(LayerField, Map<String, String>)? _choose;

  const SceneRemapMenu(
    this.inputs,
    this.destinations,
    this.excluded,
    this.limit,
    this._canMap,
    this._choose,
  ) : unavailable = null;

  const SceneRemapMenu.disabled([
    this.unavailable = 'Remapping unavailable.',
    this.excluded = const {},
  ]) : inputs = const {},
       destinations = const [],
       limit = 0,
       _canMap = null,
       _choose = null;

  bool canMap(LayerField field, String from, String to) => _canMap?.call(field, from, to) ?? false;

  LayerActionHandle? choose(LayerField field, Map<String, String> mapping) =>
      _choose?.call(field, Map.unmodifiable(mapping));
}

/// Keep each phase stable. A row always addresses a single strip and
/// a concrete value, never an instruction to toggle or nudge it.
List<LayerTarget> orderedSteps(Iterable<LayerTarget> steps) => List.unmodifiable([
  ...steps.where((step) => step.target.value == true),
  ...steps.where((step) => step.field == LayerField.fader),
  ...steps.where((step) => step.target.value == false),
]);

extension LayerStep on LayerTarget {
  Map<String, Object> toStep() => switch (field) {
    LayerField.mute => {'strip': strip, 'muted': target.value},
    LayerField.fader => {
      'strip': strip,
      'fader': {'value': target.value, 'label': target.label},
    },
    LayerField.pan => throw StateError('Pan requires a saved scene.'),
  };
}

LayerTarget? readLayerStep(Object? raw) {
  if (raw is! Map || raw.length != 2 || raw['strip'] is! String) return null;
  final mute = raw.containsKey('muted');
  final field = mute ? LayerField.mute : LayerField.fader;
  final value = raw[mute ? 'muted' : 'fader'];
  if (!mute && (value is! Map || value.length != 2)) return null;
  final target = field.parse(value);
  if (target == null) return null;
  return (strip: raw['strip'] as String, field: field, target: target);
}

class LayerActionMenu {
  final Set<String> strips;

  /// Those of [strips] that can be muted.
  final Set<String> mutes;
  final Map<String, List<LayerValue>> levels;
  final int maxSteps;
  final String? unavailable;
  const LayerActionMenu(this.strips, this.mutes, this.levels, this.maxSteps) : unavailable = null;
  const LayerActionMenu.disabled([this.unavailable = 'Actions unavailable.'])
    : strips = const {},
      mutes = const {},
      levels = const {},
      maxSteps = 0;

  List<LayerTarget> choices(String strip) => [
    if (strips.contains(strip)) ...[
      if (mutes.contains(strip))
        for (final muted in const [true, false])
          (strip: strip, field: LayerField.mute, target: LayerField.mute.parse(muted)!),
      for (final level in levels[strip] ?? const <LayerValue>[])
        (strip: strip, field: LayerField.fader, target: level),
    ],
  ];

  bool accepts(List<LayerTarget> actions) =>
      actions.length <= maxSteps &&
      actions.map((step) => step.strip).toSet().length == actions.length &&
      actions.every((step) => choices(step.strip).contains(step));
}

enum LayerStage { checking, ready, running, verified, stopped }

enum LayerOutcome { untouched, unchanged, verified, uncertain }

typedef LayerActionRow = ({
  LayerTarget action,
  SceneRemapTarget? origin,
  String name,
  String source,
  LayerValue before,
  LayerValue? companion,
  LayerOutcome outcome,
  String? partner,
  bool shared,
});

class LayerReview {
  final LayerStage stage;
  final String? message;
  final List<LayerActionRow> rows;
  const LayerReview(this.stage, {this.rows = const [], this.message});

  int get completed => rows
      .where((row) => row.outcome == LayerOutcome.verified || row.outcome == LayerOutcome.unchanged)
      .length;

  /// Count physical inputs. A single shared write needs two receipts.
  int get stepWidth => completed < rows.length && rows[completed].shared ? 2 : 1;

  LayerReview stopped(String reason, {bool inFlight = false}) {
    final start = completed;
    final result = [...rows];
    if (inFlight && start < rows.length) {
      for (var index = start; index < start + stepWidth; index++) {
        final row = rows[index];
        if (row.action.target == row.before) continue;
        result[index] = (
          action: row.action,
          origin: row.origin,
          name: row.name,
          source: row.source,
          before: row.before,
          companion: row.companion,
          outcome: LayerOutcome.uncertain,
          partner: row.partner,
          shared: row.shared,
        );
      }
    }
    return LayerReview(LayerStage.stopped, rows: List.unmodifiable(result), message: reason);
  }

  /// Every receipt must cover the exact ordered plan, names, routed inputs,
  /// original values and all previously confirmed steps. A generic ack,
  /// subscription event or incomplete frame is never a step receipt.
  static LayerReview? read(
    Map<String, dynamic> result,
    List<LayerTarget> actions,
    LayerReview previous,
  ) {
    final status = result['status'];
    final initial = previous.stage == LayerStage.checking;
    final prior = previous.completed;
    if (actions.isEmpty ||
        !initial &&
            (previous.stage != LayerStage.running || previous.rows.length != actions.length) ||
        prior >= actions.length) {
      return null;
    }
    final failed = const {'uncertain', 'cancelled', 'rejected', 'stopped'}.contains(status);
    final width = previous.stepWidth;
    final next = prior + (initial || failed ? 0 : width);
    final done = next == actions.length;
    final expected = initial
        ? 'prepared'
        : done
        ? 'verified'
        : 'progress';
    if (!failed && status != expected) return null;
    if (!failed && !done) {
      final token = result['token'];
      if (result['next_index'] is! int ||
          result['next_index'] != next ||
          token is! String ||
          token.isEmpty ||
          token.length > 128) {
        return null;
      }
    } else if (result['token'] != null || result['next_index'] != null) {
      return null;
    }
    final values = result['rows'];
    if (values is! List || values.length != actions.length) return null;
    final rows = <LayerActionRow>[];
    final origins = <String>{};
    for (final (index, action) in actions.indexed) {
      final value = values[index];
      if (value is! Map || value['strip'] != action.strip) return null;
      SceneRemapTarget? origin;
      if (const ['from', 'saved_name', 'saved_source'].any(value.containsKey)) {
        origin = sceneRemapTarget(value['from'], value['saved_name'], value['saved_source']);
        if (result['scene'] == null ||
            origin == null ||
            !origins.add(origin.strip) ||
            value.containsKey('partner') ||
            value.containsKey('shared')) {
          return null;
        }
      }
      final partner = value['partner'];
      final shared = value['shared'];
      if (partner != null &&
              (result['scene'] == null ||
                  partner is! String ||
                  partner == action.strip ||
                  shared is! bool) ||
          partner == null && shared != null) {
        return null;
      }
      final mute = action.field == LayerField.mute;
      if (mute
          ? value.containsKey('field') || value.containsKey('target')
          : value['field'] != action.field.name || value.containsKey('muted')) {
        return null;
      }
      final target = action.field.parse(value[mute ? 'muted' : 'target']);
      final before = action.field.parse(value['before']);
      final companion = (mute ? LayerField.fader : LayerField.mute).parse(value['companion']);
      if (result['scene'] == null ? companion == null : value.containsKey('companion')) {
        return null;
      }
      final name = value['name'], source = value['source'];
      if (name is! String ||
          name.length > 128 ||
          before == null ||
          target == null ||
          target != action.target ||
          (before.value == target.value) != (before.label == target.label) ||
          source is! String ||
          source.trim().isEmpty ||
          source.length > 256 ||
          RegExp(r'[\x00-\x1f\x7f]').hasMatch(name + source)) {
        return null;
      }
      if (!initial) {
        final old = previous.rows[index];
        if (old.action != action ||
            old.origin != origin ||
            old.name != name ||
            old.source != source ||
            old.partner != partner ||
            old.shared != (shared == true) ||
            old.companion != companion ||
            old.before != before) {
          return null;
        }
      }
      final changed = before != target;
      final outcome = index < next
          ? changed
                ? LayerOutcome.verified
                : LayerOutcome.unchanged
          : index < next + width &&
                changed &&
                (status == 'uncertain' || status == 'cancelled' && value['outcome'] == 'uncertain')
          ? LayerOutcome.uncertain
          : LayerOutcome.untouched;
      if (value['outcome'] != outcome.name) return null;
      rows.add((
        action: action,
        origin: origin,
        name: name,
        source: source,
        before: before,
        companion: companion,
        outcome: outcome,
        partner: partner as String?,
        shared: shared == true,
      ));
    }
    if (origins.isNotEmpty && origins.length != rows.length) return null;
    for (final (i, row) in rows.indexed) {
      if (row.partner == null) continue;
      final peer = rows.indexWhere((p) => p.action.strip == row.partner);
      if (peer < 0 || rows[peer].partner != row.action.strip || rows[peer].shared != row.shared) {
        return null;
      }
      if (row.shared &&
          ((i - peer).abs() != 1 ||
              row.before != rows[peer].before ||
              row.action.target != rows[peer].action.target ||
              row.outcome != rows[peer].outcome)) {
        return null;
      }
    }
    final stage = failed
        ? LayerStage.stopped
        : initial
        ? LayerStage.ready
        : done
        ? LayerStage.verified
        : LayerStage.running;
    return LayerReview(
      stage,
      rows: List.unmodifiable(rows),
      message: failed ? failure(result) : null,
    );
  }

  static String failure(Map<String, dynamic> result) {
    final reason = result['message'];
    return reason is String && reason.trim().isNotEmpty && reason.length <= 180
        ? plainMessage(reason)
        : 'That did not work. Check the mixer.';
  }
}
