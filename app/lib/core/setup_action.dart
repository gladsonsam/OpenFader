import 'package:flutter/foundation.dart';

/// A reviewed change to setup the whole mixer shares. The connected provider
/// decides which exist and what each one does.
class SetupAction {
  final String id, group, label;

  /// Has fields to fill in before the review.
  final bool editable;
  final String? unavailable;
  const SetupAction(
    this.id,
    this.group,
    this.label,
    this.editable,
    this.unavailable,
  );

  static SetupAction? parse(Object? raw) => switch (raw) {
    {
      'id': final String id,
      'group': final String group,
      'label': final String label,
    }
        when id.isNotEmpty && group.isNotEmpty && label.isNotEmpty =>
      SetupAction(
        id,
        group,
        label,
        raw['editable'] == true,
        raw['unavailable'] as String?,
      ),
    _ => null,
  };
}

enum SetupFieldKind {
  text,
  choice,

  /// Write-only. The mixer value is never shown.
  secret,
  readOnly,

  /// Local time of this device.
  dateTime;

  static SetupFieldKind? parse(Object? raw) => switch (raw) {
    'text' => text,
    'choice' => choice,
    'secret' => secret,
    'read_only' => readOnly,
    'date_time' => dateTime,
    _ => null,
  };
}

class SetupField {
  final String id, label;
  final SetupFieldKind kind;
  final String value;
  final List<String> choices;
  final String? hint;
  const SetupField(
    this.id,
    this.label,
    this.kind,
    this.value,
    this.choices,
    this.hint,
  );

  factory SetupField.parse(Object? raw) {
    if (raw case {
      'id': final String id,
      'label': final String label,
      'kind': final Object kind,
    }) {
      final parsed = SetupFieldKind.parse(kind);
      if (parsed != null) {
        return SetupField(
          id,
          label,
          parsed,
          raw['value'] as String? ?? '',
          _texts(raw['choices']),
          raw['hint'] as String?,
        );
      }
    }
    throw const SetupException('Unexpected mixer setup. Update OpenFader.');
  }
}

/// [target] is a strip key, or empty for a setting of the mixer itself.
typedef SetupChange = ({
  String target,
  String label,
  String before,
  String after,
});

class SetupReview {
  final String action;
  final List<SetupChange> changes;
  final List<String> lost, kept, notes, warnings;
  final String confirm;
  final bool destructive;
  const SetupReview({
    required this.action,
    required this.changes,
    required this.lost,
    required this.kept,
    required this.notes,
    required this.warnings,
    required this.confirm,
    required this.destructive,
  });

  factory SetupReview.parse(String action, Object? raw) {
    if (raw case {'changes': final List rows, 'confirm': final String confirm}
        when confirm.isNotEmpty) {
      return SetupReview(
        action: action,
        changes: List.unmodifiable([
          for (final row in rows)
            if (row case {
              'target': final String target,
              'label': final String label,
              'before': final String before,
              'after': final String after,
            })
              (target: target, label: label, before: before, after: after)
            else
              throw _invalid,
        ]),
        lost: _texts(raw['lost']),
        kept: _texts(raw['kept']),
        notes: _texts(raw['notes']),
        warnings: _texts(raw['warnings']),
        confirm: confirm,
        destructive: raw['destructive'] == true,
      );
    }
    throw _invalid;
  }
}

const _invalid = SetupException('The mixer review could not be read. Try again.');

List<String> _texts(Object? raw) => raw == null
    ? const []
    : raw is List && raw.every((v) => v is String)
    ? List.unmodifiable(raw.cast<String>())
    : throw _invalid;

class SetupException implements Exception {
  final String message;
  const SetupException(this.message);
}

abstract interface class SetupActionStore implements Listenable {
  List<SetupAction> get setupActions;

  /// Why no setup action can run now, or null.
  String? get setupUnavailable;
  Future<List<SetupField>> readSetup(String action);
  Future<SetupReview> reviewSetup(String action, Map<String, String> values);
  bool setupReviewIsCurrent(SetupReview review);

  /// Returns what to tell the operator, or throws [SetupException].
  Future<String> applySetup(SetupReview review, {String? secret});

  /// Null for a channel this mixer model has no input for.
  String? setupTargetLabel(String key);
  void closeSetup();
}
