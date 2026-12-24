import 'dart:convert';
import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart' show kIsWeb;

import 'file_dialog.dart';

/// What tells one mixer from another. A connection that was made again is
/// still the same mixer.
typedef MixerIdentity = ({
  String driver,
  String address,
  String model,
  String name,
});

typedef PickedMixerFile = ({
  String name,
  MixerIdentity mixer,
  Map<String, dynamic> document,
});

/// Settings of a mixer in an OpenFader file. What is in it belongs to the
/// driver of the mixer, which checks it before it changes anything.
abstract final class MixerFile {
  static const _maxBytes = 8 * 1024 * 1024;

  /// Null when the person closed the dialog.
  static Future<({String name, Map<String, dynamic> document})?> pick() async {
    // Some phones do not know the type of the file, so any file can be chosen
    // and is checked here.
    final file = await openDialog(
      () => FilePicker.pickFile(dialogTitle: 'Open mixer file'),
    );
    if (file == null) return null;
    final wrong = StateError('This is not an exported mixer file.');
    final buffer = BytesBuilder();
    await for (final chunk in file.readAsByteStream()) {
      if (buffer.length + chunk.length > _maxBytes) throw wrong;
      buffer.add(chunk);
    }
    try {
      final document = jsonDecode(utf8.decode(buffer.takeBytes()));
      if (document is Map<String, dynamic> && document['kind'] is String) {
        return (name: file.name, document: document);
      }
    } on FormatException {
      // Said below.
    }
    throw wrong;
  }

  /// What to tell. Null when the person closed the dialog.
  static Future<String?> save(
    Map<String, dynamic> document,
    String title,
  ) async {
    final name = title.replaceAll(RegExp(r'[\\/:*?"<>|\x00-\x1f]'), '_').trim();
    final saved = await saveFileAs(
      title: 'Save mixer file',
      name: '$name.json',
      mimeType: 'application/json',
      bytes: utf8.encode(jsonEncode(document)),
    );
    return !saved
        ? null
        : kIsWeb
        ? 'Downloaded'
        : 'File saved';
  }
}

/// The settings that an import replaced, as a file that can be imported.
class MixerFileBackup {
  final String id, driver, model, mixer;

  /// The file that was imported. Null when settings were put back.
  final String? file;
  final int savedAt;
  final Map<String, dynamic> document;
  const MixerFileBackup({
    required this.id,
    required this.driver,
    required this.model,
    required this.mixer,
    required this.file,
    required this.savedAt,
    required this.document,
  });

  DateTime get at => DateTime.fromMillisecondsSinceEpoch(savedAt);
  String get kind => document['kind'] as String;

  MixerFileBackup holding(Map<String, dynamic> document) => MixerFileBackup(
    id: id,
    driver: driver,
    model: model,
    mixer: mixer,
    file: file,
    savedAt: savedAt,
    document: document,
  );

  Map<String, Object?> toJson() => {
    'id': id,
    'driver': driver,
    'model': model,
    'mixer': mixer,
    'file': file,
    'at': savedAt,
    'document': document,
  };

  static MixerFileBackup? parse(Object? raw) {
    if (raw is! Map) return null;
    final file = raw['file'];
    return switch (raw) {
      {
        'id': final String id,
        'driver': final String driver,
        'model': final String model,
        'mixer': final String mixer,
        'at': final int at,
        'document': final Map<String, dynamic> document,
      }
          when document['kind'] is String =>
        MixerFileBackup(
          id: id,
          driver: driver,
          model: model,
          mixer: mixer,
          file: file is String ? file : null,
          savedAt: at,
          document: document,
        ),
      _ => null,
    };
  }
}
