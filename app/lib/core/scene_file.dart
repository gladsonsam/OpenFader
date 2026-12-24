import 'dart:convert';

part 'scene_file_transfer.dart';

typedef SceneFileSession = ({Object owner, int? epoch});

/// An optional read source tied to one connected mixer. No file paths,
/// slot numbers, scene recall or mixer writes are exposed here.
typedef SceneFileCapture = ({
  String provider,
  String label,
  int epoch,
  Object owner,
});

abstract interface class SceneFileStore {
  String? get currentSceneMixer;
  SceneFileSession get sceneFileSession;
  Future<Map<(String, String), Object>> previewSceneTransfer(
    SceneFileTransfer transfer,
  );
  Future<List<SceneFileFormat>> sceneFileFormats();
  Future<SceneFileReport> captureSceneFile(SceneFileFormat format);
  Future<SceneFileComparison> compareSceneFile(
    SceneFileFormat format,
    SceneFileReport document,
  );
  Future<SceneFileReport> previewSceneFile(
    SceneFileFormat format,
    String text, {
    List<Map<String, dynamic>> edits = const [],
  });
}

class SceneFileException implements Exception {
  final String message;
  const SceneFileException(this.message);

  @override
  String toString() => message;
}

const _invalid = SceneFileException('The scene file could not be read.');

class SceneFileFormat {
  final String provider;
  final String format;
  final String label;
  final List<String> extensions;
  final int maxBytes;
  final SceneFileCapture? capture;
  final bool canCompare;
  final Set<String> transferFrom;

  const SceneFileFormat._(
    this.provider,
    this.format,
    this.label,
    this.extensions,
    this.maxBytes,
    this.capture,
    this.canCompare,
    this.transferFrom,
  );

  factory SceneFileFormat.parse(Object? raw, {SceneFileCapture? source}) {
    if (raw is! Map<String, dynamic>) throw _invalid;
    final provider = raw['provider'];
    final format = raw['format'];
    final label = raw['label'];
    final extensions = raw['extensions'];
    final limit = raw['max_bytes'];
    if (provider is! String ||
        provider.isEmpty ||
        format is! String ||
        format.isEmpty ||
        label is! String ||
        label.trim().isEmpty ||
        extensions is! List ||
        extensions.isEmpty ||
        extensions.any(
          (value) =>
              value is! String || !RegExp(r'^[a-zA-Z0-9]+$').hasMatch(value),
        ) ||
        limit is! int ||
        limit <= 0) {
      throw _invalid;
    }
    final bound =
        source != null &&
        source.provider == provider &&
        raw['capture_epoch'] is int &&
        raw['capture_epoch'] == source.epoch;
    return SceneFileFormat._(
      provider,
      format,
      label,
      List<String>.unmodifiable(extensions),
      limit,
      bound ? source : null,
      bound && raw['can_compare'] == true,
      raw.containsKey('transfer_from')
          ? _transferIds(raw['transfer_from'])
          : const {},
    );
  }
}

/// Optional comparison to a provider reference. An absent address has
/// no source text and cannot be listed as a preserved field.
class SceneLayoutDelta {
  final String label;
  final int records;
  final List<String> absent;
  final int different;
  final int extra;

  const SceneLayoutDelta._(
    this.label,
    this.records,
    this.absent,
    this.different,
    this.extra,
  );

  factory SceneLayoutDelta.parse(Object raw, int lines) {
    if (raw is! Map<String, dynamic>) throw _invalid;
    final label = raw['label'];
    final count = raw['records'];
    final absent = raw['absent'];
    final different = raw['different'];
    final extra = raw['extra'];
    final unsafe = RegExp(r'[\x00-\x1f\x7f]');
    if (label is! String ||
        label.trim().isEmpty ||
        unsafe.hasMatch(label) ||
        count is! int ||
        count < 1 ||
        absent is! List ||
        absent.length > count ||
        absent.any(
          (path) => path is! String || path.isEmpty || unsafe.hasMatch(path),
        ) ||
        absent.toSet().length != absent.length ||
        different is! int ||
        different < 0 ||
        different > count - absent.length ||
        extra is! int ||
        extra < 0 ||
        count - absent.length + extra > lines ||
        absent.length + different + extra == 0) {
      throw _invalid;
    }
    return SceneLayoutDelta._(
      label,
      count,
      List<String>.unmodifiable(absent),
      different,
      extra,
    );
  }
}

class SceneFileReport {
  final SceneFileFormat format;
  final List<SceneTransferSlot> transferSlots;
  final String text;
  final String? processorLabel;
  final int lineCount;
  final List<Map<String, dynamic>> fields;
  final List<Map<String, dynamic>> comparisonFields;
  final List<Map<String, dynamic>> omissions;
  final List<Map<String, dynamic>> changes;
  final SceneLayoutDelta? layout;
  const SceneFileReport._(
    this.format,
    this.transferSlots,
    this.text,
    this.lineCount,
    this.fields,
    this.comparisonFields,
    this.omissions,
    this.changes,
    this.layout,
    this.processorLabel,
  );

  factory SceneFileReport.parse(SceneFileFormat format, Object? raw) {
    if (raw is! Map<String, dynamic> ||
        raw['provider'] != format.provider ||
        raw['format'] != format.format) {
      throw _invalid;
    }
    final text = raw['text'];
    final lines = raw['line_count'];
    if (text is! String ||
        text.isEmpty ||
        utf8.encode(text).length > format.maxBytes ||
        lines is! int ||
        lines < 1) {
      throw _invalid;
    }
    List<Map<String, dynamic>> rows(String key) {
      final list = raw[key];
      if (list is! List) throw _invalid;
      return List.unmodifiable(
        list.map((row) {
          if (row is! Map<String, dynamic> ||
              row['line'] is! int ||
              row['line'] < 1 ||
              row['line'] > lines ||
              row['path'] is! String) {
            throw _invalid;
          }
          return Map<String, dynamic>.unmodifiable(row);
        }),
      );
    }

    final fields = rows('fields');
    final comparisonFields = raw.containsKey('comparison_fields')
        ? rows('comparison_fields')
        : const <Map<String, dynamic>>[];
    final changes = rows('changes');
    final omissions = rows('omissions');
    if (fields.length != raw['field_count'] ||
        changes.length != raw['change_count']) {
      throw _invalid;
    }
    final indexed = <(String, String), Map<String, dynamic>>{};
    for (final field in fields.followedBy(comparisonFields)) {
      final key = field['key'];
      final id = field['id'];
      if (key is! String ||
          key.isEmpty ||
          id is! String ||
          id.isEmpty ||
          field['label'] is! String ||
          field['unit'] is! String ||
          indexed.containsKey((key, id)) ||
          !_validValue(field, field['value'])) {
        throw _invalid;
      }
      indexed[(key, id)] = field;
    }
    // Read-only targets share the tuple namespace but can never be edits.
    for (final field in comparisonFields) {
      indexed.remove((field['key'] as String, field['id'] as String));
    }
    final slots = raw.containsKey('transfer_slots')
        ? SceneTransferSlot._read(raw['transfer_slots'], indexed)
        : const <SceneTransferSlot>[];
    for (final change in changes) {
      final key = change['key'];
      final id = change['id'];
      if (key is! String || id is! String) throw _invalid;
      final field = indexed.remove((key, id));
      if (field == null ||
          change['to'] != field['value'] ||
          change['line'] != field['line'] ||
          change['path'] != field['path'] ||
          !_validValue(field, change['from'])) {
        throw _invalid;
      }
    }
    for (final row in omissions) {
      if (row['count'] is! int ||
          row['count'] < 1 ||
          row['reason'] is! String) {
        throw _invalid;
      }
    }
    final layout = raw['reference_layout'];
    final processor = raw['processor_label'];
    if (processor != null &&
        (processor is! String ||
            processor.trim().isEmpty ||
            fields.map((field) => field['key']).toSet().length != 1)) {
      throw _invalid;
    }
    return SceneFileReport._(
      format,
      slots,
      text,
      lines,
      fields,
      comparisonFields,
      omissions,
      changes,
      layout == null ? null : SceneLayoutDelta.parse(layout, lines),
      processor as String?,
    );
  }

  static bool _validValue(Map<String, dynamic> field, Object? value) {
    switch (field['kind']) {
      case 'text':
        return value is String &&
            field['max_bytes'] is int &&
            utf8.encode(value).length <= field['max_bytes'];
      case 'bool':
        return value is bool;
      case 'number':
        return value is num &&
            value.isFinite &&
            field['min'] is num &&
            field['max'] is num &&
            field['step'] is num &&
            field['step'] > 0 &&
            value >= field['min'] &&
            value <= field['max'];
      case 'choice':
        final options = field['choices'];
        return options is List &&
            options.every(
              (choice) =>
                  choice is Map<String, dynamic> &&
                  choice['label'] is String &&
                  choice['value'] is num,
            ) &&
            options.any((choice) => choice['value'] == value);
      default:
        return false;
    }
  }
}

typedef SceneFileDifference = ({Map<String, dynamic> field, Object mixer});

enum SceneSkip { fileOnly, mixerOnly, incompatible }

typedef SceneFileSkipped = ({String key, String label, SceneSkip reason});

/// Read-only file-unit comparison to one fresh capture. Descriptors come
/// from the open document, so numeric units and choice labels stay intact.
class SceneFileComparison {
  final int compared;
  final List<SceneFileDifference> differences;
  final List<SceneFileSkipped> skipped;
  final int filePreserved;
  final int mixerPreserved;

  const SceneFileComparison._(
    this.compared,
    this.differences,
    this.skipped,
    this.filePreserved,
    this.mixerPreserved,
  );

  factory SceneFileComparison.parse(
    SceneFileFormat format,
    SceneFileReport document,
    Object? raw,
  ) {
    if (!format.canCompare ||
        raw is! Map<String, dynamic> ||
        raw['provider'] != format.provider ||
        raw['format'] != format.format) {
      throw _invalid;
    }
    final compared = raw['compared'];
    final differences = raw['differences'];
    final skipped = raw['skipped'];
    final fileCount = raw['file_preserved'];
    final mixerCount = raw['mixer_preserved'];
    if (compared is! int ||
        compared < 0 ||
        compared > document.fields.length + document.comparisonFields.length ||
        differences is! List ||
        differences.length > compared ||
        skipped is! List ||
        fileCount is! int ||
        fileCount !=
            document.omissions.fold<int>(
              0,
              (sum, row) => sum + (row['count'] as int),
            ) ||
        mixerCount is! int ||
        mixerCount < 0) {
      throw _invalid;
    }
    final fields = {
      for (final f in document.fields.followedBy(document.comparisonFields))
        (f['key'] as String, f['id'] as String): f,
    };
    final seen = <(String, String)>{};
    (String, String) target(Object? item) {
      if (item is! Map<String, dynamic>) throw _invalid;
      final key = item['key'];
      final id = item['id'];
      if (key is! String ||
          key.isEmpty ||
          id is! String ||
          id.isEmpty ||
          !seen.add((key, id))) {
        throw _invalid;
      }
      return (key, id);
    }

    final changes = <SceneFileDifference>[];
    for (final item in differences) {
      final field = fields[target(item)];
      if (field == null ||
          item['file'] != field['value'] ||
          item['mixer'] == field['value'] ||
          !SceneFileReport._validValue(field, item['mixer'])) {
        throw _invalid;
      }
      changes.add((field: field, mixer: item['mixer'] as Object));
    }
    final excluded = <SceneFileSkipped>[];
    var unmatched = 0;
    for (final item in skipped) {
      final key = target(item);
      final reason = switch (item['reason']) {
        'file_only' => SceneSkip.fileOnly,
        'mixer_only' => SceneSkip.mixerOnly,
        'incompatible' => SceneSkip.incompatible,
        _ => throw _invalid,
      };
      final label = item['label'];
      final field = fields[key];
      if (label is! String ||
          (field == null) != (reason == SceneSkip.mixerOnly) ||
          (field != null && field['label'] != label)) {
        throw _invalid;
      }
      if (field != null) unmatched++;
      excluded.add((key: key.$1, label: label, reason: reason));
    }
    if (compared + unmatched != fields.length) throw _invalid;
    return SceneFileComparison._(
      compared,
      List.unmodifiable(changes),
      List.unmodifiable(excluded),
      fileCount,
      mixerCount,
    );
  }
}
