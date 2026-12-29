// No device APIs. Exercise the redirected pipes with a real console process.
using System;
using System.Threading;
static class Fake {
    static int Main(string[] args) {
        if(args.Length!=2 || args[0]!="--desktop" || args[1]!="simulation")return 2;
        Console.WriteLine("@hold|true");
        for(int i=0;i<5000;i++) Console.Error.WriteLine("ignored diagnostic "+i);
        Thread.Sleep(350);
        if(Console.ReadLine()!="retry" || Console.ReadLine()!="stop")return 3;
        Console.WriteLine("@count|0");
        return 0;
    }
}
