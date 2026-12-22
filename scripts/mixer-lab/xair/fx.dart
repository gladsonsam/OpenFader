import '../osc.dart';
import 'client.dart';

extension XairFx on XairProbe {
  Future<void> fxPass() async {
    await check('Fx coverage', () async {
      throw Blocked('No fx checks written yet');
    });
  }
}
