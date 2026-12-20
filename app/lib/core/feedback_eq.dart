import 'package:flutter/foundation.dart';

import '../engine.dart' show AudioSpectrumFrame;

enum FeedbackEqAction { preview, apply, cancel, status, restore, keep, dismiss }

enum FeedbackEqPhase {
  reading,
  preview,
  refused,
  applied,
  verify,
  stale,
  uncertain,
  lost,
}

/// A displayed delta carries no write authority. The store owns the private
/// receipt and requires the same review object on every user action.
typedef FeedbackEqCut = ({
  int band,
  double frequency,
  double before,
  double after,
});

@immutable
class FeedbackEqView {
  final String strip;
  final double low, high;
  final FeedbackEqPhase phase;
  final FeedbackEqCut? cut;
  final FeedbackEqAction? busy;
  final String? message;

  const FeedbackEqView({
    required this.strip,
    required this.low,
    required this.high,
    required this.phase,
    this.cut,
    this.busy,
    this.message,
  });

  bool get pending =>
      busy == FeedbackEqAction.apply ||
      (phase != FeedbackEqPhase.reading &&
          phase != FeedbackEqPhase.preview &&
          phase != FeedbackEqPhase.refused);

  FeedbackEqView update(
    FeedbackEqPhase state, {
    FeedbackEqCut? cut,
    FeedbackEqAction? busy,
    String? message,
  }) => FeedbackEqView(
    strip: strip,
    low: low,
    high: high,
    phase: state,
    cut: cut ?? this.cut,
    busy: busy,
    message: message,
  );
}

abstract interface class FeedbackEqStore {
  ValueListenable<FeedbackEqView?> get feedbackReview;
  bool openFeedbackReview(AudioSpectrumFrame? frame);
  void feedbackAction(FeedbackEqView view, FeedbackEqAction action);
  void closeFeedbackReview();
}
