/*
 * This file is auto-generated.  DO NOT MODIFY.
 * Using: /home/abrar/Android/Sdk/build-tools/35.0.0/aidl -p/home/abrar/Android/Sdk/platforms/android-35/framework.aidl -o/home/abrar/Downloads/PhoneBridge/spikes/shizuku-clip-spike/app/build/generated/aidl_source_output_dir/debug/out -I/home/abrar/Downloads/PhoneBridge/spikes/shizuku-clip-spike/app/src/main/aidl -I/home/abrar/Downloads/PhoneBridge/spikes/shizuku-clip-spike/app/src/debug/aidl -I/home/abrar/.gradle/caches/8.14.3/transforms/75394abf094ece91e54d37c247fef72b/transformed/core-1.13.0/aidl -I/home/abrar/.gradle/caches/8.14.3/transforms/caea50593593c9a60b00157405eabee8/transformed/versionedparcelable-1.1.1/aidl -d/tmp/aidl1387957092490819723.d /home/abrar/Downloads/PhoneBridge/spikes/shizuku-clip-spike/app/src/main/aidl/com/phonebridge/spike/IClipboardSpikeService.aidl
 */
package com.phonebridge.spike;
public interface IClipboardSpikeService extends android.os.IInterface
{
  /** Default implementation for IClipboardSpikeService. */
  public static class Default implements com.phonebridge.spike.IClipboardSpikeService
  {
    @Override public void destroy() throws android.os.RemoteException
    {
    }
    @Override public java.lang.String readClipboardSummary() throws android.os.RemoteException
    {
      return null;
    }
    @Override
    public android.os.IBinder asBinder() {
      return null;
    }
  }
  /** Local-side IPC implementation stub class. */
  public static abstract class Stub extends android.os.Binder implements com.phonebridge.spike.IClipboardSpikeService
  {
    /** Construct the stub at attach it to the interface. */
    @SuppressWarnings("this-escape")
    public Stub()
    {
      this.attachInterface(this, DESCRIPTOR);
    }
    /**
     * Cast an IBinder object into an com.phonebridge.spike.IClipboardSpikeService interface,
     * generating a proxy if needed.
     */
    public static com.phonebridge.spike.IClipboardSpikeService asInterface(android.os.IBinder obj)
    {
      if ((obj==null)) {
        return null;
      }
      android.os.IInterface iin = obj.queryLocalInterface(DESCRIPTOR);
      if (((iin!=null)&&(iin instanceof com.phonebridge.spike.IClipboardSpikeService))) {
        return ((com.phonebridge.spike.IClipboardSpikeService)iin);
      }
      return new com.phonebridge.spike.IClipboardSpikeService.Stub.Proxy(obj);
    }
    @Override public android.os.IBinder asBinder()
    {
      return this;
    }
    @Override public boolean onTransact(int code, android.os.Parcel data, android.os.Parcel reply, int flags) throws android.os.RemoteException
    {
      java.lang.String descriptor = DESCRIPTOR;
      if (code >= android.os.IBinder.FIRST_CALL_TRANSACTION && code <= android.os.IBinder.LAST_CALL_TRANSACTION) {
        data.enforceInterface(descriptor);
      }
      if (code == INTERFACE_TRANSACTION) {
        reply.writeString(descriptor);
        return true;
      }
      switch (code)
      {
        case TRANSACTION_destroy:
        {
          this.destroy();
          reply.writeNoException();
          break;
        }
        case TRANSACTION_readClipboardSummary:
        {
          java.lang.String _result = this.readClipboardSummary();
          reply.writeNoException();
          reply.writeString(_result);
          break;
        }
        default:
        {
          return super.onTransact(code, data, reply, flags);
        }
      }
      return true;
    }
    private static class Proxy implements com.phonebridge.spike.IClipboardSpikeService
    {
      private android.os.IBinder mRemote;
      Proxy(android.os.IBinder remote)
      {
        mRemote = remote;
      }
      @Override public android.os.IBinder asBinder()
      {
        return mRemote;
      }
      public java.lang.String getInterfaceDescriptor()
      {
        return DESCRIPTOR;
      }
      @Override public void destroy() throws android.os.RemoteException
      {
        android.os.Parcel _data = android.os.Parcel.obtain();
        android.os.Parcel _reply = android.os.Parcel.obtain();
        try {
          _data.writeInterfaceToken(DESCRIPTOR);
          boolean _status = mRemote.transact(Stub.TRANSACTION_destroy, _data, _reply, 0);
          _reply.readException();
        }
        finally {
          _reply.recycle();
          _data.recycle();
        }
      }
      @Override public java.lang.String readClipboardSummary() throws android.os.RemoteException
      {
        android.os.Parcel _data = android.os.Parcel.obtain();
        android.os.Parcel _reply = android.os.Parcel.obtain();
        java.lang.String _result;
        try {
          _data.writeInterfaceToken(DESCRIPTOR);
          boolean _status = mRemote.transact(Stub.TRANSACTION_readClipboardSummary, _data, _reply, 0);
          _reply.readException();
          _result = _reply.readString();
        }
        finally {
          _reply.recycle();
          _data.recycle();
        }
        return _result;
      }
    }
    static final int TRANSACTION_destroy = (android.os.IBinder.FIRST_CALL_TRANSACTION + 16777114);
    static final int TRANSACTION_readClipboardSummary = (android.os.IBinder.FIRST_CALL_TRANSACTION + 1);
  }
  /** @hide */
  public static final java.lang.String DESCRIPTOR = "com.phonebridge.spike.IClipboardSpikeService";
  public void destroy() throws android.os.RemoteException;
  public java.lang.String readClipboardSummary() throws android.os.RemoteException;
}
