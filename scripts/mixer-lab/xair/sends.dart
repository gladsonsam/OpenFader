import '../osc.dart';
import 'client.dart';

extension XairSends on XairProbe {
  Future<void> sendsPass() async {
    await check('Sends coverage', () async {
      throw Blocked('No sends checks written yet');
    });
  }
}
