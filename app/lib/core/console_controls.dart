import 'package:flutter/foundation.dart';

/// One provider-advertised branch or control in the current console session.
enum ConsoleControlKind {
  branch,
  integer,
  number,
  boolean,
  text,
  enumeration,
  bitset,
  action,
}

enum ConsoleControlLayout { standard, recorder, list }

class ConsoleControlChoice {
  const ConsoleControlChoice({required this.label, required this.value});
  final String label;
  final Object? value;
}

class ConsoleControlItem {
  const ConsoleControlItem({
    required this.path,
    required this.label,
    required this.kind,
    required this.session,
    required this.revision,
    this.model,
    this.value,
    this.valueKnown = false,
    this.readOnly = false,
    this.unavailableReason,
    this.unit,
    this.min,
    this.max,
    this.step,
    this.choices = const [],
    this.role,
    this.group = '',
  });

  final String path;
  final String label;
  final ConsoleControlKind kind;
  final Object session;
  final Object? revision;
  final Object? model;
  final Object? value;
  final bool valueKnown;
  final bool readOnly;
  final String? unavailableReason;
  final String? unit;
  final num? min;
  final num? max;
  final num? step;
  final List<ConsoleControlChoice> choices;

  /// The part of a recorder this is, such as `state` or `transport`.
  final String? role;

  /// Which of several recorders on one page this belongs to.
  final String group;
}

class ConsoleControlCrumb {
  const ConsoleControlCrumb({required this.label, required this.path});
  final String label;
  final String path;
}

/// The shell supplies live descriptors and guards writes against the captured
/// session, revision, model and current value; screens never access the engine.
abstract class ConsoleControlsStore extends ChangeNotifier {
  List<ConsoleControlCrumb> get breadcrumbs;
  List<ConsoleControlItem> get items;
  ConsoleControlLayout get layout;
  bool get loading;
  String? get unavailableReason;
  String? get receipt;

  /// The value of each control, by path, that waits for the mixer's answer. It
  /// shows as it was chosen and cannot be changed until then.
  Map<String, Object?> get sent;
  void open(String path);
  void refresh();
  Future<String?> write(ConsoleControlItem captured, Object? value);
}
