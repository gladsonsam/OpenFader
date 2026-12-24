// Local mixes and backups on this device. Mixes arrive only through import
// (there is no verified over-the-wire mix format) and each file is validated
// before it is stored. Nothing here touches mixer hardware.
library;

import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart';
import 'package:path_provider/path_provider.dart';

import '../core/file_dialog.dart';
import '../core/whole_file.dart';
import 'beside.dart';

/// Dismissing the platform share sheet is not a successful export.
class MixExportCancelled implements Exception {}

class LocalMix {
  final String name;
  final String file;
  final DateTime createdAt;
  final String mixerModel;

  const LocalMix(
      {required this.name,
      required this.file,
      required this.createdAt,
      required this.mixerModel});
}

class MixValidation {
  final Map<String, dynamic>? mix;
  final String? error;
  const MixValidation.ok(this.mix) : error = null;
  const MixValidation.bad(this.error) : mix = null;
}

class LocalMixStore extends ChangeNotifier {
  String? get unavailableReason => kIsWeb
      ? 'Local mix files and backups are available in the desktop and mobile apps. Browser controls use the connected computer.'
      : null;

  void _requireLocalFiles() {
    if (kIsWeb) throw UnsupportedError(unavailableReason!);
  }

  List<LocalMix> _mixes = [];
  List<LocalMix> get mixes => List.unmodifiable(_mixes);

  Future<Directory> _dir() async {
    _requireLocalFiles();
    final docs = await getApplicationDocumentsDirectory();
    final dir = Directory('${docs.path}/openfader_mixes');
    if (!await dir.exists()) await dir.create(recursive: true);
    return dir;
  }

  Future<File> _backupFile() async {
    _requireLocalFiles();
    final docs = await getApplicationDocumentsDirectory();
    return File('${docs.path}/openfader_backup.json');
  }

  static String sanitize(String name) {
    final clean =
        name.trim().replaceAll(RegExp(r'[^A-Za-z0-9 _-]+'), '').trim();
    if (clean.isEmpty) return 'mix';
    // Windows keeps these names for devices.
    if (RegExp(r'^(con|prn|aux|nul|com\d|lpt\d)$', caseSensitive: false)
        .hasMatch(clean)) {
      return '$clean mix';
    }
    return clean.length > 80 ? clean.substring(0, 80) : clean;
  }

  /// Validation shared by mix and backup imports.
  static MixValidation validateMix(dynamic decoded) {
    if (decoded is! Map<String, dynamic>) {
      return const MixValidation.bad('This file cannot be read.');
    }
    final rawName = decoded['name'];
    if (rawName is! String) {
      return const MixValidation.bad('This is not a mix saved by OpenFader.');
    }
    final name = rawName.trim();
    if (name.isEmpty || name.length > 160) {
      return const MixValidation.bad('This is not a mix saved by OpenFader.');
    }
    return MixValidation.ok(decoded);
  }

  Future<void> refresh() async {
    if (kIsWeb) return;
    final dir = await _dir();
    final out = <LocalMix>[];
    await for (final e in dir.list()) {
      if (e is! File || !e.path.endsWith('.json')) continue;
      try {
        final decoded = jsonDecode(await e.readAsString());
        if (decoded is! Map<String, dynamic>) continue;
        final name = '${decoded['name'] ?? ''}';
        if (name.isEmpty) continue;
        final created = DateTime.tryParse('${decoded['createdAt'] ?? ''}') ??
            DateTime.fromMillisecondsSinceEpoch(0);
        out.add(LocalMix(
            name: name,
            file: e.uri.pathSegments.last,
            createdAt: created,
            mixerModel: '${decoded['mixerModel'] ?? 'Local mix'}'));
      } catch (_) {
        // Skip unreadable files; never crash the list.
      }
    }
    out.sort((a, b) => b.createdAt.compareTo(a.createdAt));
    _mixes = out;
    notifyListeners();
  }

  Future<String?> importMix() async {
    _requireLocalFiles();
    final picked = await openDialog(() => FilePicker.pickFiles(
        type: FileType.custom, allowedExtensions: ['json']));
    final file = picked.firstOrNull;
    if (file == null) return 'cancelled';
    final buffer = BytesBuilder(copy: false);
    await for (final chunk in file.readAsByteStream()) {
      if (buffer.length + chunk.length > 5 * 1024 * 1024) {
        return 'File is larger than 5 MB.';
      }
      buffer.add(chunk);
    }
    final bytes = buffer.takeBytes();
    dynamic decoded;
    try {
      decoded = jsonDecode(utf8.decode(bytes));
    } catch (_) {
      return 'This file cannot be read.';
    }
    final check = validateMix(decoded);
    if (check.mix == null) return check.error;
    final dir = await _dir();
    final name = sanitize('${check.mix!['name']}');
    final stamped = {
      ...check.mix!,
      'name': '${check.mix!['name']}'.trim(),
      'createdAt': DateTime.now().toIso8601String(),
    };
    var target = File('${dir.path}/$name.json');
    var n = 1;
    while (await target.exists()) {
      n++;
      target = File('${dir.path}/$name $n.json');
    }
    await writeWhole(target, utf8.encode(jsonEncode(stamped)));
    await refresh();
    return null;
  }

  Future<void> exportMix(LocalMix mix) async {
    final dir = await _dir();
    final file = File('${dir.path}/${mix.file}');
    if (!await file.exists()) {
      throw FileSystemException('The mix file is missing.', file.path);
    }
    await exportFile('Save mix', '${sanitize(mix.name)}.json',
        await file.readAsBytes());
  }

  /// A phone hands the file to its share sheet, a computer asks where to save
  /// it. Throws [MixExportCancelled] when the person closed that.
  static Future<void> exportFile(
      String title, String name, Uint8List bytes) async {
    final done = Platform.isAndroid || Platform.isIOS
        ? await shareBytes(bytes, name: name, subject: name)
        : await saveFileAs(
            title: title,
            name: name,
            mimeType: 'application/json',
            bytes: bytes);
    if (!done) throw MixExportCancelled();
  }

  Future<void> deleteMix(LocalMix mix) async {
    final dir = await _dir();
    final file = File('${dir.path}/${mix.file}');
    if (await file.exists()) await file.delete();
    await refresh();
  }

  Future<void> deleteAll() async {
    final dir = await _dir();
    await for (final e in dir.list()) {
      if (e is File && e.path.endsWith('.json')) {
        await e.delete();
      }
    }
    final backup = await _backupFile();
    if (await backup.exists()) {
      await backup.delete();
    }
    await refresh();
  }

  /// The mixes as a backup holds them, and the files that cannot be read.
  /// Those stay where they are, and must not stop a backup of the others.
  Future<({List<Map<String, dynamic>> mixes, List<String> damaged})>
      backupMixes() async {
    final dir = await _dir();
    final mixes = <Map<String, dynamic>>[];
    final damaged = <String>[];
    await for (final e in dir.list()) {
      if (e is! File || !e.path.endsWith('.json')) continue;
      Map<String, dynamic>? mix;
      try {
        mix = validateMix(jsonDecode(utf8.decode(await e.readAsBytes()))).mix;
      } on FormatException {
        // It is damaged.
      }
      mix == null ? damaged.add(e.uri.pathSegments.last) : mixes.add(mix);
    }
    return (mixes: mixes, damaged: damaged);
  }

  Future<void> snapshotBackup() async {
    final file = await _backupFile();
    final (:mixes, :damaged) = await backupMixes();
    await writeWhole(
      file,
      utf8.encode(jsonEncode({
        'format': 'open-fader-backup',
        'version': 1,
        'createdAt': DateTime.now().toIso8601String(),
        'mixes': [
          ...mixes,
          if (damaged.isNotEmpty) ...await _lastGood(file, damaged, mixes),
        ],
      })),
    );
  }

  /// What the backup [file] still has of the [damaged] mix files. It is not
  /// already in [mixes].
  static Future<List<Map<String, dynamic>>> _lastGood(File file,
      List<String> damaged, List<Map<String, dynamic>> mixes) async {
    if (!await file.exists()) return const [];
    final Object? old;
    try {
      old = jsonDecode(utf8.decode(await file.readAsBytes()));
    } on FormatException {
      return const [];
    }
    final rows = old is Map ? old['mixes'] : null;
    final present = {for (final mix in mixes) jsonEncode(mix)};
    bool lost(Map<String, dynamic> mix) {
      // The file of a second mix with this name has a number.
      final name = RegExp.escape(sanitize('${mix['name']}'));
      final own = RegExp('^$name( \\d+)?\\.json\$');
      return damaged.any(own.hasMatch) && !present.contains(jsonEncode(mix));
    }

    return [
      if (rows is List)
        for (final row in rows)
          if (validateMix(row).mix case final mix? when lost(mix)) mix,
    ];
  }

  /// Adds mixes of a backup beside the present ones. One that is here already
  /// is left out.
  Future<void> addMixes(List<Map<String, dynamic>> added) async {
    String content(Map<String, dynamic> mix) => jsonEncode({
          ...mix,
          'name': null,
          'createdAt': null,
        });
    String nameOf(Map<String, dynamic> mix) => '${mix['name']}'.trim();
    final own = (await backupMixes()).mixes;
    final dir = await _dir();
    for (final mix in added) {
      if (own.any((other) =>
          nameOf(other).startsWith(nameOf(mix)) &&
          content(other) == content(mix))) {
        continue;
      }
      final names = {for (final other in own) nameOf(other).toLowerCase()};
      final next = {
        ...mix,
        'name': freeName(
            nameOf(mix), (name) => names.contains(name.toLowerCase()),
            max: 160),
        'createdAt': DateTime.now().toIso8601String(),
      };
      final name = sanitize('${next['name']}');
      var target = File('${dir.path}/$name.json');
      for (var n = 2; await target.exists(); n++) {
        target = File('${dir.path}/$name $n.json');
      }
      await writeWhole(target, utf8.encode(jsonEncode(next)));
      own.add(next);
    }
    await refresh();
  }

  /// On a computer all programs share the folder for temporary files, so it is
  /// never emptied there.
  bool get hasCache => !kIsWeb && (Platform.isAndroid || Platform.isIOS);

  /// The size of the files that [clearCache] removes.
  Future<int> cacheBytes() async {
    if (!hasCache) return 0;
    var total = 0;
    final folder = await getTemporaryDirectory();
    await for (final entry in folder.list(recursive: true)) {
      if (entry is File) total += await entry.length();
    }
    return total;
  }

  /// Clears temporary files of this app only. Mixes, recents and preferences
  /// stay.
  Future<void> clearCache() async {
    if (!hasCache) return;
    final folder = await getTemporaryDirectory();
    await for (final entry in folder.list()) {
      try {
        await entry.delete(recursive: true);
      } on FileSystemException catch (error) {
        debugPrint('A temporary file is in use: $error');
      }
    }
  }
}
